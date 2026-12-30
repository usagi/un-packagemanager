//! Dedicated user-mode owner for one AgentLink installation and one external profile.
//! The caller supplies private redirected handles. No service installation or shell.
use crate::portable::{self, Manifest, Source};
const PRODUCT: &str = "un-agent-link";
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{BufRead, BufReader, Read, Seek, Write},
    os::windows::{
        io::{AsRawHandle, BorrowedHandle},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::System::{
    Console::*,
    Pipes::GetNamedPipeServerProcessId,
    Threading::{CREATE_NEW_CONSOLE, CREATE_NO_WINDOW},
};

fn claim(dir: &Path) -> Result<File> {
    let p = dir.join(".unpm-supervisor.lock");
    portable::regular(&p)?;
    let f = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(p)?;
    f.try_lock().context(crate::language::msg(
        crate::language::Msg::DiagnosticAnotherSupervisorOwnsThisPlacementOrProfile,
    ))?;
    Ok(f)
}
fn wait(child: &mut Child) -> Result<()> {
    let end = Instant::now() + Duration::from_secs(12);
    loop {
        if let Some(s) = child.try_wait()? {
            ensure!(s.success(), "child failed: {s}");
            return Ok(());
        }
        ensure!(Instant::now() < end, "timeout; inspect service, no retry");
        thread::sleep(Duration::from_millis(40));
    }
}
// A process-local handler is not inherited. The null handler sets an inheritable
// ignore flag, which would make the next service generation ignore Ctrl+C.
unsafe extern "system" fn keep_owner(event: u32) -> i32 {
    i32::from(event == CTRL_C_EVENT)
}
fn interrupt(child: &mut Child) -> Result<()> {
    ensure!(
        child.try_wait()?.is_none(),
        crate::language::msg(crate::language::Msg::DiagnosticChildAlreadyExited)
    );
    // Attach only to our CREATE_NEW_CONSOLE child. Never detach from a caller's console.
    struct Detach;
    impl Drop for Detach {
        fn drop(&mut self) {
            unsafe {
                FreeConsole();
            }
        }
    }
    unsafe {
        ensure!(
            AttachConsole(child.id()) != 0,
            crate::language::msg(crate::language::Msg::DiagnosticCannotAttachToPrivateChildConsole)
        );
        let _detach = Detach;
        ensure!(
            SetConsoleCtrlHandler(Some(keep_owner), 1) != 0,
            crate::language::msg(crate::language::Msg::DiagnosticCannotProtectSupervisor)
        );
        let mut members = [0u32; 3];
        ensure!(
            GetConsoleProcessList(members.as_mut_ptr(), 3) == 2
                && members[..2].contains(&std::process::id())
                && members[..2].contains(&child.id())
                && child.try_wait()?.is_none(),
            crate::language::msg(crate::language::Msg::DiagnosticUnexpectedConsoleOwner)
        );
        ensure!(
            GenerateConsoleCtrlEvent(CTRL_C_EVENT, 0) != 0,
            crate::language::msg(crate::language::Msg::DiagnosticCannotRequestCleanShutdown)
        );
        wait(child)
    }
}

// Only return known categories; the daemon may print sensitive configuration.
fn failure_reason(bytes: &[u8]) -> &'static str {
    let ja = crate::language::japanese();
    let text = String::from_utf8_lossy(bytes).to_ascii_lowercase();
    let has = |patterns: &[&str]| patterns.iter().any(|p| text.contains(p));
    let (jp, en) = if has(&["address already in use", "os error 10048", "addrinuse"]) {
        ("待受アドレスが使用中です", "Listening address in use")
    } else if has(&[
        "permission denied",
        "access is denied",
        "os error 10013",
        "access denied",
    ]) {
        ("アクセスが拒否されました", "Access denied")
    } else if has(&[
        "pipe creation failed",
        "pipe accept failed",
        "invalid pipe directory",
    ]) {
        (
            "名前付きパイプの初期化に失敗しました",
            "Named pipe initialization failed",
        )
    } else if has(&["certificate", "tls error"]) {
        ("証明書またはTLSエラー", "Certificate or TLS error")
    } else if has(&["database", "sqlite"]) {
        ("データベースエラー", "Database error")
    } else if has(&["config", "invalid json", "expected value at line"]) {
        ("設定の読み込みに失敗しました", "Configuration error")
    } else if has(&["zenoh", "bind failed"]) {
        ("ネットワーク初期化エラー", "Network initialization error")
    } else {
        ("原因を特定できません", "Unclassified daemon error")
    };
    if ja { jp } else { en }
}
type Diagnostics = std::sync::mpsc::Receiver<&'static str>;
fn diagnostics(mut src: impl Read + Send + 'static) -> std::io::Result<Diagnostics> {
    let (tx, rx) = std::sync::mpsc::channel();
    thread::Builder::new()
        .name("daemon-stderr".into())
        .spawn(move || {
            let mut tail = Vec::new();
            let mut buf = [0; 4096];
            loop {
                match src.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        tail.extend_from_slice(&buf[..n]);
                        if tail.len() > 8192 {
                            tail.drain(..tail.len() - 8192);
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
            let _ = tx.send(failure_reason(&tail));
        })?;
    Ok(rx)
}

struct Owner {
    root: PathBuf,
    state: PathBuf,
    actor: String,
    ops: String,
    source: Source,
    child: Option<Child>,
    diagnostic: Option<Diagnostics>,
    active: Option<Manifest>,
    _placement: File,
    _profile: File,
}
impl Owner {
    fn new(args: &[String]) -> Result<Self> {
        ensure!(args.len() == 4, "--supervise ROOT STATE ACTOR OPERATOR");
        let root = Path::new(&args[0]);
        let state = Path::new(&args[1]);
        ensure!(
            root.is_absolute()
                && state.is_absolute()
                && portable::directory(root)?
                && portable::directory(state)?,
            crate::language::msg(crate::language::Msg::DiagnosticAbsoluteDirectoriesRequired)
        );
        let root = root.canonicalize()?;
        let state = state.canonicalize()?;
        let manager = std::env::current_exe()?.canonicalize()?;
        ensure!(
            !root.starts_with(&state)
                && !state.starts_with(&root)
                && !manager.starts_with(&root)
                && !manager.starts_with(&state),
            crate::language::msg(
                crate::language::Msg::DiagnosticStandaloneManagerAndSeparateStateRequired
            )
        );
        for n in &args[2..] {
            ensure!(
                !n.starts_with('-')
                    && n.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                    && portable::regular(&state.join(n))?,
                crate::language::msg(crate::language::Msg::DiagnosticInvalidProfileName)
            );
        }
        ensure!(
            !args[2].eq_ignore_ascii_case(&args[3]),
            crate::language::msg(crate::language::Msg::DiagnosticDistinctOperatorRequired)
        );
        #[cfg(feature = "rehearsal")]
        let source = Source::Directory(
            PathBuf::from(
                std::env::var_os("UNPM_REHEARSAL_SOURCE")
                    .context("local rehearsal source required")?,
            )
            .canonicalize()?,
        );
        #[cfg(not(feature = "rehearsal"))]
        let source = Source::Github;
        Ok(Self {
            _placement: claim(&root)?,
            _profile: claim(&state)?,
            root,
            state,
            actor: args[2].clone(),
            ops: args[3].clone(),
            source,
            child: None,
            diagnostic: None,
            active: None,
        })
    }
    fn db_lock(&self) -> Result<File> {
        let path = self.state.join("ual.lock");
        portable::regular(&path)?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)?;
        lock.try_lock().context(crate::language::msg(
            crate::language::Msg::DiagnosticDatabaseInUse,
        ))?;
        Ok(lock)
    }
    fn verify(&self) -> Result<Manifest> {
        ensure!(
            !self.root.join(".unpm-transaction").try_exists()?,
            crate::language::msg(crate::language::Msg::DiagnosticRecoverFirst)
        );
        let m = Manifest::load(&self.root)?;
        ensure!(
            m.id == PRODUCT && m.executable()? == "un-agent-link.exe",
            crate::language::msg(crate::language::Msg::DiagnosticUnsupportedService)
        );
        let offer = self
            .source
            .offers_for(PRODUCT)?
            .into_iter()
            .find(|o| o.version == m.version)
            .context(crate::language::msg(
                crate::language::Msg::DiagnosticReleaseMissing,
            ))?;
        let tmp = tempfile::tempdir()?;
        let verified = self.source.verify_package(&offer, tmp.path())?;
        ensure!(
            m == verified,
            crate::language::msg(
                crate::language::Msg::DiagnosticInstalledManifestDiffersFromRelease
            )
        );
        m.verify(&self.root)?;
        Ok(m)
    }
    fn command(&self, profile: &str) -> Command {
        let mut c = Command::new(self.root.join("un-agent-link.exe"));
        c.current_dir(&self.state)
            .arg("--config")
            .arg(self.state.join(profile))
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        c
    }
    fn cli(&self, profile: &str, args: &[&str]) -> Result<Value> {
        let mut out = tempfile::tempfile()?;
        let mut child = self
            .command(profile)
            .args(args)
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(out.try_clone()?)
            .spawn()?;
        wait(&mut child)
            .with_context(|| format!("AgentLink {}", args.first().copied().unwrap_or("command")))?;
        out.rewind()?;
        ensure!(
            out.metadata()?.len() <= 1 << 20,
            crate::language::msg(crate::language::Msg::DiagnosticOversizedIpcReply)
        );
        Ok(serde_json::from_reader(out)?)
    }
    fn db(&self) -> Result<()> {
        ensure!(
            self.cli(&self.actor, &["db-check"])?["db_version"] == 3,
            crate::language::msg(crate::language::Msg::DiagnosticDbV3Required)
        );
        Ok(())
    }
    fn clear_child(&mut self) {
        self.child = None;
        self.active = None;
        self.diagnostic = None;
    }
    fn reap(&mut self) -> Result<Option<anyhow::Error>> {
        let Some(child) = self.child.as_mut() else {
            return Ok(None);
        };
        let Some(status) = child.try_wait()? else {
            return Ok(None);
        };
        let pid = child.id();
        let reason = self
            .diagnostic
            .take()
            .and_then(|rx| rx.recv_timeout(Duration::from_millis(200)).ok())
            .unwrap_or_else(|| failure_reason(&[]));
        self.clear_child();
        Ok(Some(anyhow::anyhow!(
            "{} (PID {pid}, {status}) — {reason}",
            crate::language::msg(crate::language::Msg::DiagnosticOwnedChildExited)
        )))
    }
    fn can_quit(&mut self) -> Result<bool> {
        let _ = self.reap()?;
        Ok(self.child.is_none())
    }
    fn same(&mut self) -> Result<u32> {
        let key = hex::encode(Sha256::digest(self.state.as_os_str().as_encoded_bytes()));
        let name = format!(r"\\.\pipe\un-agent-link-{key}");
        let mut pid = 0;
        let mut last = None;
        for _ in 0..40 {
            if let Some(e) = self.reap()? {
                return Err(e);
            }
            let expected = self
                .child
                .as_ref()
                .context(crate::language::msg(
                    crate::language::Msg::DiagnosticNoOwnedChild,
                ))?
                .id();
            match File::options().read(true).write(true).open(&name) {
                Ok(pipe) => {
                    let valid =
                        unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut pid) } != 0
                            && pid == expected;
                    if let Some(e) = self.reap()? {
                        return Err(e);
                    }
                    ensure!(
                        valid,
                        crate::language::msg(crate::language::Msg::DiagnosticIpcOwnerMismatch)
                    );
                    return Ok(pid);
                }
                Err(e) => last = Some(e),
            }
            thread::sleep(Duration::from_millis(50));
        }
        if let Some(e) = self.reap()? {
            return Err(e);
        }
        Err(last.expect("at least one IPC attempt")).context(crate::language::msg(
            crate::language::Msg::DiagnosticNoMatchingIpcEndpoint,
        ))
    }
    fn op(&mut self, cmd: &str) -> Result<Value> {
        self.same()?;
        let v = self.cli(&self.ops, &["operator", cmd])?;
        self.same()?;
        Ok(v)
    }

    // Keep the pre-stop value outside either replaceable installation. A
    // crash or mismatch must not let a subsequent stop overwrite it.
    fn carry(&mut self, prepare: bool, resume: bool) -> Result<bool> {
        let path = self.state.join(".unpm-ual-checkpoint");
        let exists = portable::regular(&path)?;
        let status = self.op("status")?;
        if status["protocol"] != 2 || status["update_checkpoint"] != 1 {
            ensure!(!exists, "AgentLink update verification required");
            return Ok(false);
        }
        if !prepare && !exists {
            return Ok(false);
        }
        let report = self.op("update-check")?;
        let key = report["checkpoint"]
            .as_str()
            .context("missing AgentLink checkpoint")?;
        ensure!(
            report["protocol"] == 2
                && report["mode"] == "draining"
                && key.len() == 64
                && key
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
            "invalid AgentLink checkpoint"
        );
        if exists {
            let mut saved = Vec::new();
            File::open(&path)?.take(65).read_to_end(&mut saved)?;
            ensure!(
                saved == key.as_bytes(),
                "AgentLink work changed; reconcile before resuming"
            );
        } else {
            let mut tmp = tempfile::NamedTempFile::new_in(&self.state)?;
            tmp.write_all(key.as_bytes())?;
            tmp.as_file().sync_all()?;
            tmp.persist_noclobber(&path)?;
        }
        if resume {
            self.same()?;
            let opened = self.cli(&self.ops, &["operator", "resume-update", key])?;
            ensure!(
                opened["mode"] == "open" && opened["checkpoint"] == key,
                "AgentLink resume not confirmed"
            );
            self.same()?;
            std::fs::remove_file(path)?;
        }
        Ok(true)
    }
    fn drained(&mut self, mode: &str) -> Result<()> {
        let s = self.op("status")?;
        let d = &s["drain"];
        ensure!(
            s["mode"] == mode
                && s["pending_notices"] == 0
                && [
                    "unanswered",
                    "unread_replies",
                    "outstanding_transfers",
                    "uncertain"
                ]
                .iter()
                .all(|k| d[*k] == 0)
                && d.as_object().is_some_and(|x| x.values().all(|n| *n == 0)),
            crate::language::msg(
                crate::language::Msg::DiagnosticPendingOrUncertainNoAutomaticResume
            )
        );
        let r = self.op("unresolved")?;
        ensure!(
            r["entries"] == json!([]) && r.get("next") == Some(&Value::Null),
            crate::language::msg(crate::language::Msg::DiagnosticUnresolvedWork)
        );
        Ok(())
    }
    fn status(&mut self) -> Result<Value> {
        if self.child.is_none() {
            return Ok(json!({"mode":"stopped"}));
        }
        let pid = self.same()?;
        let s = self.op("status")?;
        Ok(
            json!({"pid":pid,"version":self.active.as_ref().context(crate::language::msg(crate::language::Msg::DiagnosticMissingIdentity))?.version,"mode":s["mode"],"update_checkpoint":s["update_checkpoint"],"protocol":s["protocol"],"drain":s["drain"],"pending_notices":s["pending_notices"]}),
        )
    }

    fn start(&mut self, after_change: bool) -> Result<()> {
        ensure!(
            self.child.is_none(),
            crate::language::msg(crate::language::Msg::DiagnosticAlreadySupervised)
        );
        let _guard = portable::lock(&self.root)?;
        let trusted = self.verify()?;
        let lock = self.db_lock()?;
        if after_change
            || self.state.join("un-agent-link-node.sqlite3").try_exists()?
            || self
                .state
                .join("un-agent-link-local.sqlite3")
                .try_exists()?
        {
            self.db()?
        }
        // A noninteractive SSH parent can pass CTRL_C_IGNORE even through
        // CREATE_NEW_CONSOLE. Restore delivery before spawning our private child.
        // Never change a shared console's handlers.
        ensure!(
            unsafe { GetConsoleCP() } == 0,
            "supervisor must run without an attached console"
        );
        if unsafe { SetConsoleCtrlHandler(None, 0) } == 0 {
            return Err(std::io::Error::last_os_error()).context("enable private daemon Ctrl+C");
        }
        let mut cmd = self.command(&self.actor);
        let (reader, writer) = std::io::pipe()?;
        let diagnostic = diagnostics(reader)?;
        cmd.arg("daemon")
            .env("UAL_SUPERVISED_STOP", "stdin-v1")
            .stdin(Stdio::piped())
            .stderr(writer)
            .stdout(Stdio::null())
            .creation_flags(CREATE_NEW_CONSOLE)
            .show_window(0);
        drop(lock);
        self.child = Some(cmd.spawn()?);
        drop(cmd);
        self.diagnostic = Some(diagnostic);
        self.active = Some(trusted);
        self.same()?;
        let status = self.op("status")?;
        if !self.carry(false, false)? && (after_change || status["mode"] == "frozen") {
            self.drained("frozen")?;
            self.op("thaw")?;
            self.drained("draining")?;
        }
        Ok(())
    }
    fn stop(&mut self) -> Result<File> {
        self.same()?;
        self.db()?;
        match self.op("status")?["mode"].as_str() {
            Some("open") => {
                self.op("pause")?;
            }
            Some("draining" | "frozen") => {}
            _ => bail!(crate::language::msg(
                crate::language::Msg::DiagnosticUnexpectedMode
            )),
        }
        let checkpoint = self.carry(true, false)?;
        if !checkpoint {
            if self.op("status")?["mode"] != "frozen" {
                self.drained("draining")?;
                self.op("freeze")?;
            }
            self.drained("frozen")?;
        }
        self.same()?;
        let child = self.child.as_mut().context(crate::language::msg(
            crate::language::Msg::DiagnosticNoChild,
        ))?;
        if checkpoint {
            child
                .stdin
                .as_mut()
                .context("missing private pipe")?
                .write_all(b"stop\n")?;
            wait(child)?;
        } else {
            interrupt(child)?;
        }
        self.clear_child();
        let guard = self.db_lock()?;
        self.db()?;
        Ok(guard)
    }
    fn active(&self) -> Result<Manifest> {
        let m = self.active.as_ref().context(crate::language::msg(
            crate::language::Msg::DiagnosticNoOwnedChild,
        ))?;
        ensure!(
            !self.root.join(".unpm-transaction").try_exists()? && Manifest::load(&self.root)? == *m,
            crate::language::msg(crate::language::Msg::DiagnosticInstalledVersionChanged)
        );
        m.verify(&self.root)?;
        Ok(m.clone())
    }
    fn dispatch(&mut self, line: &str) -> Result<Value> {
        self.checked(line, None)
    }
    fn checked(&mut self, line: &str, digest: Option<&str>) -> Result<Value> {
        if let Some(e) = self.reap()? {
            return Err(e);
        }
        match line {
            "status" => {}
            "start" => self.start(false)?,
            "stop" => {
                let _guard = portable::lock(&self.root)?;
                self.active()?;
                self.stop()?;
            }
            "recover" => {
                ensure!(
                    self.child.is_none(),
                    crate::language::msg(crate::language::Msg::DiagnosticStopFirst)
                );
                let _guard = self.db_lock()?;
                portable::recover(&self.root)?;
                let m = self.verify()?;
                self.db()?;
                return Ok(json!({"mode":"stopped","version":m.version}));
            }
            "resume" => {
                let _guard = portable::lock(&self.root)?;
                self.active()?;
                self.db()?;
                if self.carry(false, true)? {
                    return self.status();
                }
                self.drained("draining")?;
                ensure!(
                    self.op("resume")?["mode"] == "open",
                    crate::language::msg(crate::language::Msg::DiagnosticResumeFailed)
                );
            }
            _ => {
                let version = line.strip_prefix("update ").context(crate::language::msg(
                    crate::language::Msg::DiagnosticInvalidRequest,
                ))?;
                let old = self.active()?;
                let source = self.source.clone();
                let target = source
                    .offers_for(PRODUCT)?
                    .into_iter()
                    .find(|o| o.version.to_string() == version && o.version != old.version)
                    .context(crate::language::msg(
                        crate::language::Msg::DiagnosticInvalidTarget,
                    ))?;
                ensure!(
                    digest.is_none_or(|d| d == target.sha256()),
                    crate::language::msg(crate::language::Msg::DiagnosticReleaseChanged)
                );
                let mut lock = None;
                portable::apply_with_shutdown(&self.root.clone(), &old, &source, &target, || {
                    lock = Some(self.stop()?);
                    Ok(())
                })?;
                drop(lock);
                self.start(true)?;
            }
        }
        self.status()
    }
}

pub fn run(args: &[String]) -> Result<()> {
    // Duplicate the caller's pipes before temporarily attaching to a private console.
    let duplicate = |handle| -> Result<File> {
        let raw = unsafe { GetStdHandle(handle) };
        ensure!(
            !raw.is_null() && raw as isize != -1,
            crate::language::msg(crate::language::Msg::DiagnosticRedirectedPipesRequired)
        );
        Ok(File::from(
            unsafe { BorrowedHandle::borrow_raw(raw) }.try_clone_to_owned()?,
        ))
    };
    let input = duplicate(STD_INPUT_HANDLE)?;
    let mut out = duplicate(STD_OUTPUT_HANDLE)?;
    let mut owner = Owner::new(args)?;
    for line in BufReader::new(input).lines() {
        let line = line?;
        if line == "quit" && owner.can_quit()? {
            return Ok(());
        }
        let reply = match owner.dispatch(&line) {
            Ok(state) => json!({"ok":true,"state":state}),
            Err(e) => json!({"ok":false,"error":format!("{e:#}")}),
        };
        writeln!(out, "{reply}")?;
        out.flush()?;
    }
    ensure!(
        owner.can_quit()?,
        crate::language::msg(crate::language::Msg::DiagnosticControlChannelLostNoAutomaticRestart)
    );
    Ok(())
}

pub mod status {
    use super::*;
    use std::sync::{Mutex, OnceLock};
    use windows::{
        Win32::{System::Com::*, UI::Shell::*},
        core::{HSTRING, Interface},
    };
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub enum Mode {
        Stopped,
        Open,
        Draining,
        Frozen,
        Recovery,
    }
    pub type Choice = (semver::Version, String);
    #[derive(Clone, PartialEq, Debug)]
    pub struct Snapshot {
        pub mode: Mode,
        pub version: String,
        pub choices: Vec<Choice>,
        pub pid: u32,
        pub clear: bool,
        pub persistent: bool,
        stamp: String,
        pub warning: String,
    }
    struct Session {
        owner: Owner,
        feed: Option<Vec<Choice>>,
        args: String,
    }
    static SESSION: OnceLock<Mutex<Session>> = OnceLock::new();
    fn session() -> std::sync::MutexGuard<'static, Session> {
        SESSION.get().unwrap().lock().unwrap()
    }
    pub fn init(args: &[String]) -> Result<()> {
        let owner = Owner::new(&args[1..])?;
        let a = owner
            .root
            .to_str()
            .context(crate::language::msg(
                crate::language::Msg::DiagnosticInvalidPath,
            ))?
            .trim_start_matches(r"\\?\");
        let b = owner
            .state
            .to_str()
            .context(crate::language::msg(
                crate::language::Msg::DiagnosticInvalidPath,
            ))?
            .trim_start_matches(r"\\?\");
        ensure!(
            !a.starts_with("UNC\\")
                && !b.starts_with("UNC\\")
                && !a.ends_with('\\')
                && !b.ends_with('\\'),
            crate::language::msg(crate::language::Msg::DiagnosticLocalSubdirectoriesRequired)
        );
        let args = format!(
            "--agent-login \"{a}\" \"{b}\" {} {}",
            owner.actor, owner.ops
        );
        ensure!(
            args.encode_utf16().count() < 1000,
            crate::language::msg(crate::language::Msg::DiagnosticProfilePathTooLong)
        );
        ensure!(
            SESSION
                .set(Mutex::new(Session {
                    owner,
                    feed: None,
                    args
                }))
                .is_ok(),
            crate::language::msg(crate::language::Msg::DiagnosticAlreadyInitialized)
        );
        Ok(())
    }
    pub fn running() -> bool {
        session().owner.child.is_some()
    }
    pub fn refresh() {
        session().feed = None
    }
    pub fn login() -> Result<()> {
        let mut s = session();
        ensure!(
            s.shortcut(None)?,
            crate::language::msg(crate::language::Msg::DiagnosticLoginDisabled)
        );
        s.owner.start(false)
    }
    impl Session {
        fn shortcut(&self, change: Option<bool>) -> Result<bool> {
            struct Apt;
            impl Drop for Apt {
                fn drop(&mut self) {
                    unsafe { CoUninitialize() }
                }
            }
            unsafe {
                CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
                let _apt = Apt;
                #[cfg(not(feature = "rehearsal"))]
                let folder = {
                    let ptr = SHGetKnownFolderPath(&FOLDERID_Startup, KF_FLAG_DEFAULT, None)?;
                    let name = ptr.to_string();
                    CoTaskMemFree(Some(ptr.0.cast()));
                    PathBuf::from(name?)
                };
                #[cfg(feature = "rehearsal")]
                let folder = self.owner.state.join("test-startup");
                let exe = crate::self_update::launcher()?;
                let id = hex::encode(Sha256::digest(self.args.as_bytes()));
                let path = folder.join(format!("UNPM-AgentLink-{}.lnk", &id[..20]));
                if !path.try_exists()? && change != Some(true) {
                    return Ok(false);
                }
                let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
                let file: IPersistFile = link.cast()?;
                if path.try_exists()? {
                    portable::regular(&path)?;
                    file.Load(&HSTRING::from(path.as_path()), STGM_READ)?;
                    let mut target = [0u16; 2048];
                    let mut args = [0u16; 2048];
                    link.GetPath(&mut target, std::ptr::null_mut(), 0)?;
                    link.GetArguments(&mut args)?;
                    let text = |u: &[u16]| String::from_utf16(u.split(|v| *v == 0).next().unwrap());
                    ensure!(
                        text(&args)? == self.args && Path::new(&text(&target)?) == exe,
                        crate::language::msg(crate::language::Msg::DiagnosticStartupEntryChanged)
                    );
                    if change == Some(false) {
                        std::fs::remove_file(&path)?;
                        return Ok(false);
                    }
                    return Ok(true);
                }
                ensure!(
                    portable::directory(&folder)?,
                    crate::language::msg(
                        crate::language::Msg::DiagnosticStartupDirectoryUnavailable
                    )
                );
                link.SetPath(&HSTRING::from(exe.as_path()))?;
                link.SetArguments(&HSTRING::from(self.args.as_str()))?;
                let temp = tempfile::Builder::new()
                    .suffix(".tmp")
                    .tempfile_in(&folder)?
                    .into_temp_path();
                file.Save(&HSTRING::from(temp.to_path_buf().as_path()), true)?;
                temp.persist_noclobber(path)?;
                Ok(true)
            }
        }
        fn snapshot(&mut self) -> Result<Snapshot> {
            let mut warning = String::new();
            let persistent = self.shortcut(None).unwrap_or_else(|e| {
                warning = crate::language::format(
                    crate::language::Msg::StartupCheckError,
                    &[("error", &format!("{:#}", e))],
                );
                false
            });
            let o = &mut self.owner;
            if let Some(c) = o.child.as_mut()
                && c.try_wait()?.is_some()
            {
                o.child = None;
                o.active = None;
                warning = crate::language::msg(
                    crate::language::Msg::SupervisorBackgroundProcessExitedCheckTheCause,
                )
                .into();
            }
            let mut v = Snapshot {
                mode: Mode::Recovery,
                version: "—".into(),
                pid: 0,
                clear: false,
                persistent,
                choices: vec![],
                stamp: String::new(),
                warning,
            };
            let marker = o.root.join(".unpm-transaction");
            if marker.try_exists()? {
                v.stamp = format!("{:?}", marker.metadata()?.modified()?);
                return Ok(v);
            }
            let m = Manifest::load(&o.root)?;
            ensure!(
                m.id == PRODUCT,
                crate::language::msg(crate::language::Msg::DiagnosticUnsupportedProduct)
            );
            v.stamp = hex::encode(Sha256::digest(std::fs::read(
                o.root.join("un-package.json"),
            )?));
            v.version = m.version.to_string();
            let r = o.status()?;
            v.pid = r["pid"].as_u64().unwrap_or_default() as u32;
            v.mode = match r["mode"].as_str() {
                Some("open") => Mode::Open,
                Some("draining") => Mode::Draining,
                Some("frozen") => Mode::Frozen,
                Some("stopped") => Mode::Stopped,
                _ => bail!(crate::language::msg(
                    crate::language::Msg::DiagnosticUnknownState
                )),
            };
            v.clear = r["pending_notices"] == 0
                && r["drain"].as_object().is_some_and(|d| {
                    !d.is_empty()
                        && d.iter().all(|(k, x)| {
                            *x == 0
                                || (k == "unanswered"
                                    && x.is_u64()
                                    && r["protocol"] == 2
                                    && r["update_checkpoint"] == 1)
                        })
                });
            if self.feed.is_none() {
                match o.source.offers_for(PRODUCT) {
                    Ok(list) => {
                        self.feed = Some(
                            list.into_iter()
                                .map(|e| (e.version.clone(), e.sha256()))
                                .collect(),
                        )
                    }
                    Err(e) => {
                        v.warning = crate::language::format(
                            crate::language::Msg::ServiceFetchError,
                            &[("error", &format!("{:#}", e))],
                        );
                        return Ok(v);
                    }
                }
            }
            v.choices = self
                .feed
                .as_ref()
                .unwrap()
                .iter()
                .filter(|c| c.0 != m.version)
                .cloned()
                .collect();
            Ok(v)
        }
    }
    pub fn read(_: &[String]) -> Result<Snapshot> {
        session().snapshot()
    }
    pub fn apply(
        _: &[String],
        expected: &Snapshot,
        cmd: &str,
        target: Option<&Choice>,
    ) -> Result<()> {
        let mut s = session();
        ensure!(
            &s.snapshot()? == expected,
            crate::language::msg(crate::language::Msg::SupervisorTargetStateChanged)
        );
        match cmd {
            "login" => {
                let enabled = s.shortcut(None)?;
                ensure!(
                    enabled == expected.persistent,
                    crate::language::msg(crate::language::Msg::DiagnosticRegistrationChanged)
                );
                s.shortcut(Some(!enabled))?;
            }
            "agent-update" => {
                let (version, hash) = target.filter(|t| expected.choices.contains(t)).context(
                    crate::language::msg(crate::language::Msg::DiagnosticTargetChanged),
                )?;
                s.owner.checked(&format!("update {version}"), Some(hash))?;
            }
            "agent-recover" => {
                s.owner.dispatch("recover")?;
                s.owner.start(false)?;
            }
            "agent-start" | "agent-stop" | "agent-resume" => {
                s.owner.dispatch(&cmd[6..])?;
            }
            _ => bail!(crate::language::msg(
                crate::language::Msg::DiagnosticUnsupportedOperation
            )),
        }
        Ok(())
    }
}

#[cfg(test)]
mod supervisor_tests {
    use super::*;

    #[test]
    fn exited_child_without_ipc_releases_owner() -> Result<()> {
        let root = tempfile::tempdir()?;
        let state = tempfile::tempdir()?;
        for file in ["actor", "ops"] {
            File::create(state.path().join(file))?;
        }
        let mut owner = Owner::new(&[
            root.path().to_str().unwrap().into(),
            state.path().to_str().unwrap().into(),
            "actor".into(),
            "ops".into(),
        ])?;
        let mut child = Command::new(std::env::current_exe()?)
            .arg("--list")
            .stdout(Stdio::null())
            .spawn()?;
        child.wait()?;
        owner.child = Some(child);
        let mut output = vec![b'x'; 65536];
        output.extend_from_slice(b"invalid config PRIVATE_MARKER");
        owner.diagnostic = Some(diagnostics(std::io::Cursor::new(output))?);
        let error = owner.same().unwrap_err().to_string();
        assert!(error.contains("PID"));
        assert!(!error.contains("PRIVATE_MARKER"));
        assert!(owner.can_quit()?);
        assert!(owner.diagnostic.is_none());
        assert_eq!(owner.status()?["mode"], "stopped");
        Ok(())
    }
}
