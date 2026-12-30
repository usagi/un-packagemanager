//! AgentLink v3 user service. systemd is the only owner of the daemon.
use super::*;
use rustix::io::{FdFlags, fcntl_setfd};
use std::{
    os::unix::{net::UnixStream, process::CommandExt},
    process::{Command, Stdio},
    thread,
    time::Duration,
};
pub(super) const INTENT: &str = ".unpm-service";
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Intent {
    unit: String,
    invocation: String,
    old: String,
    target: Option<String>,
    clean: bool,
}
impl Intent {
    fn load(root: &Path) -> Result<Self> {
        Ok(serde_json::from_slice(&bounded(&root.join(INTENT), 2048)?)?)
    }
}

struct Agent<'a> {
    root: &'a Path,
    state: &'a Path,
    actor: &'a str,
    operator: &'a str,
    unit: String,
}
#[derive(Debug, PartialEq)]
struct Identity {
    pid: u32,
    invocation: String,
}

fn output(command: &mut Command) -> Result<Vec<u8>> {
    let result = command.stdin(Stdio::null()).output()?;
    ensure!(
        result.status.success(),
        "{} failed ({})",
        command
            .get_args()
            .nth(2)
            .unwrap_or_default()
            .to_string_lossy(),
        result.status
    );
    Ok(result.stdout)
}
fn bounded_cmd(program: &Path) -> Command {
    let mut cmd = Command::new("/usr/bin/timeout");
    cmd.args(["--foreground", "15s"]).arg(program);
    cmd
}
fn valid_id(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())
}
fn safe_name(s: &str) -> bool {
    !s.is_empty()
        && s != "."
        && s != ".."
        && !s.starts_with('-')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

impl Agent<'_> {
    fn exe(&self) -> PathBuf {
        self.root.join("current/un-agent-link")
    }
    fn cli(&self, actor: &str, args: &[&str]) -> Result<Value> {
        let raw = output(
            bounded_cmd(&self.exe())
                .current_dir(self.state)
                .arg("--config")
                .arg(self.state.join(actor))
                .args(args),
        )
        .context(crate::language::msg(
            crate::language::Msg::DiagnosticAgentlinkCommandFailed,
        ))?;
        Ok(serde_json::from_slice(&raw)?)
    }
    fn op(&self, cmd: &str) -> Result<Value> {
        self.cli(self.operator, &["operator", cmd])
            .with_context(|| format!("operator {cmd}"))
    }
    fn db(&self) -> Result<()> {
        ensure!(
            self.cli(self.actor, &["db-check"])?["db_version"] == 3,
            crate::language::msg(crate::language::Msg::DiagnosticDbV3Required)
        );
        Ok(())
    }
    fn clear(s: &Value) -> bool {
        let d = &s["drain"];
        [
            "unanswered",
            "unread_replies",
            "outstanding_transfers",
            "uncertain",
        ]
        .iter()
        .all(|k| d[*k] == 0)
            && d.as_object().is_some_and(|v| v.values().all(|n| *n == 0))
            && s["pending_notices"] == 0
    }

    // Keep the pre-stop value outside either replaceable installation. A
    // crash or mismatch must not let a subsequent stop overwrite it.
    fn carry(&self, prepare: bool, resume: bool) -> Result<bool> {
        let path = self.state.join(".unpm-ual-checkpoint");
        let exists = exists(&path)?;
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
            let saved = bounded(&path, 64)?;
            ensure!(
                saved == key.as_bytes(),
                "AgentLink work changed; reconcile before resuming"
            );
        } else {
            publish(self.state, ".unpm-ual-checkpoint", key.as_bytes())?;
        }
        if resume {
            let opened = self.cli(self.operator, &["operator", "resume-update", key])?;
            ensure!(
                opened["mode"] == "open" && opened["checkpoint"] == key,
                "AgentLink resume not confirmed"
            );

            std::fs::remove_file(path)?;
        }
        Ok(true)
    }
    fn drained(&self, mode: &str) -> Result<()> {
        let s = self.op("status")?;
        ensure!(
            s["mode"] == mode,
            crate::language::msg(crate::language::Msg::DiagnosticUnexpectedAdmissionState)
        );
        ensure!(
            Self::clear(&s),
            crate::language::msg(
                crate::language::Msg::DiagnosticPendingOrUncertainWorkServiceKeptPaused
            )
        );
        let r = self.op("unresolved")?;
        ensure!(
            r["entries"] == json!([]) && r.get("next") == Some(&Value::Null),
            crate::language::msg(crate::language::Msg::DiagnosticUnresolvedWork)
        );
        Ok(())
    }
    fn ctl(&self, action: &str) -> Command {
        let mut cmd = bounded_cmd(Path::new("/usr/bin/systemctl"));
        cmd.args(["--user", action, &self.unit]);
        cmd
    }
    fn unit_text(&self) -> Result<String> {
        let manager = crate::self_update::launcher()?;
        let manager = manager.to_str().context(crate::language::msg(
            crate::language::Msg::DiagnosticManagerEncoding,
        ))?;
        let root = self.root.to_str().context(crate::language::msg(
            crate::language::Msg::DiagnosticRootEncoding,
        ))?;
        let state = self.state.to_str().context(crate::language::msg(
            crate::language::Msg::DiagnosticStateEncoding,
        ))?;
        for s in [manager, root, state] {
            ensure!(
                s.trim() == s && !s.chars().any(|c| c.is_control() || "%\\\"$".contains(c)),
                crate::language::msg(crate::language::Msg::DiagnosticUnsupportedUnitPath)
            );
        }
        ensure!(
            !Path::new(manager).starts_with(self.root)
                && !Path::new(manager).starts_with(self.state),
            crate::language::msg(crate::language::Msg::DiagnosticKeepTheManagerOutsideManagedPaths)
        );
        let actor = self.actor;
        Ok(format!(
            r#"[Unit]
Description=UN-AgentLink managed by UNPM

[Service]
Type=exec
WorkingDirectory={state}
ExecStart="{manager}" agent-exec "{root}" "{actor}"
ExecStopPost="{manager}" agent-receipt "{root}"
Restart=always
RestartSec=250ms
RestartPreventExitStatus=75
SuccessExitStatus=75
SendSIGKILL=no
TimeoutStopSec=10s
UMask=0077
StandardOutput=null
StandardError=null

[Install]
WantedBy=default.target
"#
        ))
    }
    // A transient fallback is allowed only when no unit file is installed.
    fn installed(&self) -> Result<bool> {
        let data = String::from_utf8(output(self.ctl("show").args([
            "-p",
            "LoadState,Transient,FragmentPath,DropInPaths,NeedDaemonReload",
        ]))?)?;
        let get = |key: &str| {
            data.lines()
                .find_map(|s| s.strip_prefix(key))
                .context(crate::language::msg(
                    crate::language::Msg::DiagnosticMissingUnitProperty,
                ))
        };
        if get("LoadState=")? == "not-found" {
            return Ok(false);
        }
        ensure!(
            get("LoadState=")? == "loaded",
            crate::language::msg(crate::language::Msg::DiagnosticUnitIsMaskedOrNotLoadable)
        );
        if get("Transient=")? == "yes" {
            return Ok(false);
        }
        let path = Path::new(get("FragmentPath=")?).canonicalize()?;
        ensure!(
            get("NeedDaemonReload=")? == "no"
                && get("DropInPaths=")?.is_empty()
                && path.file_name() == Some(self.unit.as_ref())
                && path.symlink_metadata()?.uid() == rustix::process::geteuid().as_raw()
                && bounded(&path, 65536)? == self.unit_text()?.as_bytes(),
            crate::language::msg(crate::language::Msg::DiagnosticUnitDefinitionChangedOrNotOwned)
        );
        Ok(true)
    }
    fn identity(&self) -> Result<Identity> {
        let info = String::from_utf8(output(self.ctl("show").args([
            "-p",
            "MainPID,InvocationID,ActiveState,Restart,SendSIGKILL,Transient",
        ]))?)?;
        let get = |key: &str| {
            info.lines()
                .find_map(|s| s.strip_prefix(key))
                .context(crate::language::msg(
                    crate::language::Msg::DiagnosticMissingUnitProperty,
                ))
        };
        ensure!(
            get("ActiveState=")? == "active"
                && (get("Transient=")? == "yes" || self.installed()?)
                && get("Restart=")? == "always"
                && get("SendSIGKILL=")? == "no",
            crate::language::msg(crate::language::Msg::DiagnosticUnexpectedUserService)
        );
        let pid = get("MainPID=")?.parse::<u32>()?;
        let invocation = get("InvocationID=")?.to_owned();
        ensure!(
            pid > 1 && valid_id(&invocation),
            crate::language::msg(crate::language::Msg::DiagnosticMissingMainProcess)
        );
        let proc = PathBuf::from(format!("/proc/{pid}"));
        ensure!(
            fs::read_link(proc.join("exe"))? == self.exe().canonicalize()?
                && fs::read_link(proc.join("cwd"))? == self.state,
            crate::language::msg(crate::language::Msg::DiagnosticServicePathMismatch)
        );
        let socket = UnixStream::connect(self.state.join("ual.sock"))?;
        let peer = rustix::net::sockopt::socket_peercred(socket)?;
        ensure!(
            peer.pid.as_raw_nonzero().get() as u32 == pid && peer.uid == rustix::process::geteuid(),
            crate::language::msg(crate::language::Msg::DiagnosticIpcProcessMismatch)
        );
        Ok(Identity { pid, invocation })
    }
    fn same(&self, id: &Identity) -> Result<()> {
        ensure!(
            self.identity()? == *id,
            crate::language::msg(crate::language::Msg::DiagnosticServiceGenerationChanged)
        );
        Ok(())
    }
    fn launch(&self) -> Result<Identity> {
        if self.installed()? {
            output(&mut self.ctl("start"))?;
        } else {
            let manager = crate::self_update::launcher()?;
            let post = manager.to_str().context(crate::language::msg(
                crate::language::Msg::DiagnosticManagerPath,
            ))?;
            ensure!(
                !post.contains(['%', '\\', '"', '$', '\n']),
                crate::language::msg(crate::language::Msg::DiagnosticUnsupportedManagerPath)
            );
            let root = self.root.to_str().unwrap();
            ensure!(
                !root.contains(['%', '\\', '"', '$', '\n'])
                    && !self.state.to_str().unwrap().contains('%'),
                crate::language::msg(crate::language::Msg::DiagnosticUnsupportedServicePath)
            );
            output(
                bounded_cmd(Path::new("/usr/bin/systemd-run"))
                    .args([
                        "--user",
                        "--quiet",
                        "--collect",
                        "--expand-environment=no",
                        "--unit",
                        &self.unit,
                        "-p",
                        "Type=exec",
                        "-p",
                        "Restart=always",
                        "-p",
                        "RestartSec=250ms",
                        "-p",
                        "SendSIGKILL=no",
                        "-p",
                        "TimeoutStopSec=10s",
                        "-p",
                        "UMask=0077",
                        "-p",
                        "RestartPreventExitStatus=75",
                        "-p",
                        "StandardOutput=null",
                        "-p",
                        "StandardError=null",
                        "-p",
                        &format!("ExecStopPost=\"{post}\" agent-receipt \"{root}\""),
                        "--working-directory",
                    ])
                    .arg(self.state)
                    .arg(&manager)
                    .arg("agent-exec")
                    .arg(self.root)
                    .arg(self.actor),
            )?;
        }
        for _ in 0..100 {
            if let Ok(id) = self.identity() {
                self.op("status")?;
                self.same(&id)?;
                return Ok(id);
            }
            thread::sleep(Duration::from_millis(75));
        }
        bail!("service did not become ready: {}", self.unit)
    }
    fn start(&self, after_update: bool) -> Result<()> {
        let guard = real_dir(self.root)?;
        guard.try_lock_shared()?;
        ensure!(
            !exists(&self.root.join(INTENT))? && !exists(&self.root.join(MARK))?,
            crate::language::msg(crate::language::Msg::DiagnosticRecoveryRequired)
        );
        let v = current(self.root)?;
        ensure_ready(self.root, &v)?;
        if after_update || self.state.join("un-agent-link-node.sqlite3").try_exists()? {
            self.db()?;
        }
        ensure!(
            !exists(&self.state.join("ual.sock"))?,
            crate::language::msg(crate::language::Msg::DiagnosticSocketExistsInspectRunningOwner)
        );
        let id = self.launch()?;
        if !self.carry(false, false)? && (after_update || self.op("status")?["mode"] == "frozen") {
            self.drained("frozen")?;
            self.same(&id)?;
            self.op("thaw")?;
            self.drained("draining")?;
        }
        self.same(&id)?;
        println!(
            "{} pid={} version={} mode={}",
            self.unit,
            id.pid,
            v,
            self.op("status")?["mode"]
        );
        Ok(())
    }
    fn stop(&self, target: Option<&str>, expected: Option<&str>) -> Result<()> {
        let guard = real_dir(self.root)?;
        guard.try_lock_shared()?;
        ensure!(
            !exists(&self.root.join(MARK))? && !exists(&self.root.join(INTENT))?,
            crate::language::msg(crate::language::Msg::DiagnosticUnfinishedMaintenance)
        );
        let old = current(self.root)?;
        ensure_ready(self.root, &old)?;
        if let Some(new) = target {
            ensure!(
                new != old,
                crate::language::msg(crate::language::Msg::DiagnosticAlreadyActive)
            );
            ensure_ready(self.root, new)?;
        }
        let id = self.identity()?;
        ensure!(
            expected.is_none_or(|s| s == id.invocation),
            crate::language::msg(crate::language::Msg::DiagnosticServiceGenerationChanged)
        );
        self.db()?;
        self.same(&id)?;
        match self.op("status")?["mode"].as_str() {
            Some("open") => {
                self.op("pause")?;
            }
            Some("draining" | "frozen") => {}
            _ => bail!(crate::language::msg(
                crate::language::Msg::DiagnosticUnknownAdmissionState
            )),
        }
        if !self.carry(true, false)? {
            if self.op("status")?["mode"] != "frozen" {
                self.drained("draining")?;
                self.same(&id)?;
                self.op("freeze")?;
            }
            self.drained("frozen")?;
        }
        self.same(&id)?;
        let intent = Intent {
            unit: self.unit.clone(),
            invocation: id.invocation.clone(),
            old: old.clone(),
            target: target.map(String::from),
            clean: false,
        };
        publish(self.root, INTENT, &serde_json::to_vec(&intent)?)?;
        stop_at("gated");
        self.same(&id)?;
        output(&mut self.ctl("stop"))?;
        ensure!(
            !Path::new(&format!("/proc/{}", id.pid)).try_exists()?,
            crate::language::msg(crate::language::Msg::DiagnosticOldPidStillPresent)
        );
        println!("stopped pid={} version={old}", id.pid);
        Ok(())
    }
    fn finish(&self, switch: bool) -> Result<()> {
        let request = Intent::load(self.root)?;
        ensure!(
            request.unit == self.unit && valid_id(&request.invocation),
            crate::language::msg(crate::language::Msg::DiagnosticMaintenanceOwnerMismatch)
        );
        if !request.clean && !switch {
            let v = current(self.root)?;
            ensure!(
                v == request.old,
                crate::language::msg(
                    crate::language::Msg::DiagnosticUnexpectedVersionBeforeCleanStop
                )
            );
            ensure_ready(self.root, &v)?;
            let id = self.identity()?;
            ensure!(
                id.invocation == request.invocation,
                crate::language::msg(crate::language::Msg::DiagnosticDifferentServiceGeneration)
            );
            if !self.carry(false, false)? {
                self.drained("frozen")?;
            }
            self.same(&id)?;
            output(&mut self.ctl("stop"))?;
        }
        let lock = real_dir(self.root)?;
        lock.try_lock().context(crate::language::msg(
            crate::language::Msg::DiagnosticInstallationBusy,
        ))?;
        let Intent {
            unit,
            invocation,
            old,
            target,
            clean,
        } = Intent::load(self.root)?;
        ensure!(
            clean
                && unit == request.unit
                && invocation == request.invocation
                && old == request.old
                && target == request.target,
            crate::language::msg(crate::language::Msg::DiagnosticCleanStopNotConfirmed)
        );
        let db_lock = File::open(self.state.join("ual.lock"))?;
        db_lock.try_lock().context(crate::language::msg(
            crate::language::Msg::DiagnosticDbOwnerStillRunning,
        ))?;
        ensure!(
            !exists(&self.state.join("ual.sock"))?,
            crate::language::msg(crate::language::Msg::DiagnosticIpcStillPresent)
        );
        recover(self.root)?;
        let v = current(self.root)?;
        ensure!(
            v == old || Some(&v) == target.as_ref(),
            crate::language::msg(crate::language::Msg::DiagnosticUnexpectedActiveVersion)
        );
        ensure_ready(self.root, &v)?;
        self.db()?;
        if switch {
            ensure!(
                v == old,
                crate::language::msg(crate::language::Msg::DiagnosticStaleVersion)
            );
            if let Some(t) = &target {
                activate(self.root, t)?;
            }
        }
        self.db()?;
        fs::remove_file(self.root.join(INTENT))?;
        root_sync(self.root)?;
        Ok(())
    }
}
// Called by systemd for each termination. Record success only for the exact frozen generation.
fn receipt(root: &Path) -> Result<()> {
    let intent = root.join(INTENT);
    if !exists(&intent)? {
        return Ok(());
    }
    let mut request = Intent::load(root)?;
    if env::var("INVOCATION_ID")? == request.invocation
        && env::var("SERVICE_RESULT")? == "success"
        && env::var("EXIT_CODE")? == "exited"
        && env::var("EXIT_STATUS")? == "0"
    {
        request.clean = true;
        let mut f = tempfile::NamedTempFile::new_in(root)?;
        f.write_all(&serde_json::to_vec(&request)?)?;
        f.as_file().sync_all()?;
        f.persist(intent)?;
        root_sync(root)?;
    }
    Ok(())
}
fn exec(root: &Path, actor: &str) -> Result<()> {
    let guard = real_dir(root)?;
    if guard.try_lock_shared().is_err() || exists(&root.join(INTENT))? || exists(&root.join(MARK))?
    {
        std::process::exit(75)
    }
    ensure_ready(root, &current(root)?)?;
    fcntl_setfd(&guard, FdFlags::empty())?;
    Err(Command::new(root.join("current/un-agent-link"))
        .arg("--config")
        .arg(env::current_dir()?.join(actor))
        .arg("daemon")
        .exec()
        .into())
}
pub(super) fn dispatch(a: &[String]) -> Result<()> {
    let root = Path::new(&a[1]);
    if a[0] == "agent-receipt" && a.len() == 2 {
        return receipt(root);
    }
    if a[0] == "agent-exec" && a.len() == 3 && safe_name(&a[2]) {
        return exec(root, &a[2]);
    }
    ensure!(
        a.len() == 5 + usize::from(a[0] == "agent-update"),
        "agent-{{unit-name,unit,start,update,stop,recover,resume}} ROOT STATE ACTOR OPERATOR [VERSION]"
    );
    let (svc, _controller) = bind(a)?;
    execute(&svc, a, None)
}
fn bind(a: &[String]) -> Result<(Agent<'_>, File)> {
    let root = Path::new(&a[1]);
    let state = Path::new(&a[2]);
    ensure!(
        root.canonicalize()? == root
            && state.canonicalize()? == state
            && !state.starts_with(root)
            && !root.starts_with(state),
        crate::language::msg(crate::language::Msg::DiagnosticSeparateCanonicalDirectoriesRequired)
    );
    real_dir(root)?;
    let controller = real_dir(state)?;
    controller.try_lock().context(crate::language::msg(
        crate::language::Msg::DiagnosticAnotherSupervisorIsActive,
    ))?;
    for key in &a[3..5] {
        ensure!(
            safe_name(key) && state.join(key).symlink_metadata()?.is_file(),
            crate::language::msg(crate::language::Msg::DiagnosticInvalidConfigName)
        );
    }
    let key = hash(&serde_json::to_vec(&a[1..5])?);
    let svc = Agent {
        root,
        state,
        actor: &a[3],
        operator: &a[4],
        unit: format!("unpm-ual-{}.service", &key[..24]),
    };
    Ok((svc, controller))
}
fn execute(svc: &Agent<'_>, a: &[String], expected: Option<&str>) -> Result<()> {
    let root = svc.root;
    match a[0].as_str() {
        "agent-unit" => {
            print!("{}", svc.unit_text()?);
            Ok(())
        }
        "agent-unit-name" => {
            println!("{}", svc.unit);
            Ok(())
        }
        "agent-status" => {
            ensure_ready(root, &current(root)?)?;
            let id = svc.identity()?;
            let state = svc.op("status")?;
            svc.same(&id)?;
            println!("{}", state);
            Ok(())
        }
        "agent-start" => svc.start(false),
        "agent-stop" => {
            svc.stop(None, expected)?;
            svc.finish(false)
        }
        "agent-update" => {
            svc.stop(Some(&a[5]), expected)?;
            stop_at("stopped");
            svc.finish(true)?;
            svc.start(true)
        }
        "agent-recover" => {
            svc.finish(false)?;
            svc.start(true)
        }
        "agent-resume" => {
            let guard = real_dir(root)?;
            guard.try_lock_shared()?;
            ensure!(
                !exists(&root.join(INTENT))? && !exists(&root.join(MARK))?,
                crate::language::msg(crate::language::Msg::DiagnosticRecoveryRequired)
            );
            ensure_ready(root, &current(root)?)?;
            let id = svc.identity()?;
            ensure!(
                expected.is_none_or(|s| s == id.invocation),
                crate::language::msg(crate::language::Msg::DiagnosticServiceGenerationChanged)
            );
            svc.db()?;
            svc.same(&id)?;
            if svc.carry(false, true)? {
                return svc.same(&id);
            }
            svc.drained("draining")?;
            svc.same(&id)?;
            ensure!(
                svc.op("resume")?["mode"] == "open",
                crate::language::msg(crate::language::Msg::DiagnosticNotResumed)
            );
            svc.same(&id)
        }
        _ => bail!(crate::language::msg(
            crate::language::Msg::DiagnosticUnknownAgentCommand
        )),
    }
}

pub(super) mod status {
    include!("status.rs");
}
