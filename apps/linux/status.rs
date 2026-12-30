use super::*;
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
    invocation: Option<String>,
    stamp: String,
}
fn observe(s: &Agent<'_>) -> Result<Snapshot> {
    let root = s.root;
    let guard = real_dir(root)?;
    guard.try_lock_shared()?;
    let mut view = Snapshot {
        mode: Mode::Stopped,
        version: current(root)?,
        choices: vec![],
        pid: 0,
        clear: false,
        persistent: s.installed()?,
        invocation: None,
        stamp: String::new(),
    };
    if exists(&root.join(INTENT))? {
        ensure!(
            Intent::load(root)?.unit == s.unit,
            crate::language::msg(crate::language::Msg::DiagnosticMaintenanceOwnerMismatch)
        );
        view.mode = Mode::Recovery;
        view.stamp = hash(&bounded(&root.join(INTENT), 2048)?);
        return Ok(view);
    }
    ensure!(
        !exists(&root.join(MARK))?,
        crate::language::msg(crate::language::Msg::DiagnosticRunRecoverFirst)
    );
    view.stamp = check(root, &view.version)?;
    ensure!(
        !exists(&marker(root, &view.version)?)?,
        crate::language::msg(crate::language::Msg::DiagnosticOrphanedMarker)
    );
    for e in fs::read_dir(root)? {
        let e = e?;
        let name = e.file_name();
        let Some(v) = name.to_str().and_then(|n| n.strip_prefix("un-agent-link-")) else {
            continue;
        };
        if v == view.version || folder(v).is_err() || !e.file_type()?.is_dir() {
            continue;
        }
        let meta = e.path().join(META);
        if exists(&meta)? {
            view.choices
                .push((v.parse()?, hash(&bounded(&meta, MAX_RECORD)?)));
        }
    }
    view.choices.sort_unstable_by(|a, b| {
        b.0.pre
            .is_empty()
            .cmp(&a.0.pre.is_empty())
            .then_with(|| b.cmp(a))
    });
    let state = String::from_utf8(output(s.ctl("show").args(["-p", "ActiveState,MainPID"]))?)?;
    let has = |v| state.lines().any(|l| l == v);
    if has("ActiveState=inactive") && has("MainPID=0") {
        ensure!(
            !exists(&s.state.join("ual.sock"))?,
            crate::language::msg(crate::language::Msg::DiagnosticSocketStillPresent)
        );
        return Ok(view);
    }
    let id = s.identity()?;
    let info = s.op("status")?;
    s.same(&id)?;
    view.pid = id.pid;
    view.invocation = Some(id.invocation);
    let mut eligible = info.clone();
    if info["protocol"] == 2
        && info["update_checkpoint"] == 1
        && info["drain"]["unanswered"].is_u64()
    {
        eligible["drain"]["unanswered"] = json!(0);
    }
    view.clear = Agent::clear(&eligible);
    view.mode = match info["mode"].as_str() {
        Some("open") => Mode::Open,
        Some("draining") => Mode::Draining,
        Some("frozen") => Mode::Frozen,
        _ => bail!(crate::language::msg(
            crate::language::Msg::DiagnosticUnknownAdmissionState
        )),
    };
    Ok(view)
}
pub fn read(a: &[String]) -> Result<Snapshot> {
    let (svc, _controller) = bind(a)?;
    observe(&svc)
}
pub fn apply(a: &[String], prior: &Snapshot, cmd: &str, selected: Option<&Choice>) -> Result<()> {
    let (svc, _controller) = bind(a)?;
    ensure!(
        observe(&svc)? == *prior,
        crate::language::msg(crate::language::Msg::StatusStateChangedActionCanceledRefreshAnd)
    );
    let target = || {
        selected
            .filter(|key| prior.choices.contains(key))
            .context(crate::language::msg(
                crate::language::Msg::StatusVersionNoLongerAvailable,
            ))
    };
    let mut args = a.to_vec();
    args[0] = cmd.into();
    match (cmd, prior.mode) {
        ("switch-stopped", Mode::Stopped) => {
            let guard = real_dir(svc.root)?;
            guard.try_lock().context(crate::language::msg(
                crate::language::Msg::DiagnosticInstallationBusy,
            ))?;
            let lock = File::open(svc.state.join("ual.lock"))?;
            lock.try_lock().context(crate::language::msg(
                crate::language::Msg::DiagnosticDbOwnerStillRunning,
            ))?;
            ensure!(
                !exists(&svc.state.join("ual.sock"))?
                    && !exists(&svc.root.join(MARK))?
                    && !exists(&svc.root.join(INTENT))?
                    && current(svc.root)? == prior.version
                    && check(svc.root, &prior.version)? == prior.stamp,
                crate::language::msg(crate::language::Msg::DiagnosticServiceStateChanged)
            );
            let (v, digest) = target()?;
            let v = v.to_string();
            ensure_ready(svc.root, &v)?;
            ensure!(
                check(svc.root, &v)? == *digest,
                crate::language::msg(crate::language::Msg::DiagnosticPackageChanged)
            );
            svc.db()?;
            // Check the target binary against the existing DB before committing current.
            let raw = output(
                bounded_cmd(&svc.root.join(folder(&v)?).join("un-agent-link"))
                    .current_dir(svc.state)
                    .arg("--config")
                    .arg(svc.state.join(svc.actor))
                    .arg("db-check"),
            )?;
            ensure!(
                serde_json::from_slice::<Value>(&raw)?["db_version"] == 3,
                crate::language::msg(crate::language::Msg::DiagnosticDbV3Required)
            );
            return activate(svc.root, &v);
        }
        ("agent-start", Mode::Stopped) | ("agent-recover", Mode::Recovery) => {}
        ("agent-resume", Mode::Draining) if prior.clear => {}
        ("agent-stop" | "agent-update", Mode::Open | Mode::Frozen | Mode::Draining)
            if prior.clear =>
        {
            if cmd == "agent-update" {
                args.push(target()?.0.to_string());
            }
        }
        _ => bail!(crate::language::msg(
            crate::language::Msg::DiagnosticOperationUnavailable
        )),
    }
    execute(&svc, &args, prior.invocation.as_deref())
}
