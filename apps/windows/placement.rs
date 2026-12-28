use serde::{Deserialize, Serialize};
use std::{fs, io::Write};

#[derive(Default, Serialize, Deserialize)]
struct Index {
    last: u32,
    entries: Vec<Entry>,
}
fn display(path: &Path) -> String {
    let s = path.to_string_lossy();
    if let Some(net) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{net}")
    } else {
        s.strip_prefix(r"\\?\").unwrap_or(&s).into()
    }
}
fn label(path: &Path) -> String {
    let mut name = path.file_name().unwrap_or_default();
    if name.eq_ignore_ascii_case("UNVET")
        && let Some(parent) = path.parent().and_then(Path::file_name)
    {
        name = parent;
    }
    name.to_string_lossy().into_owned()
}
fn checked(path: &Path) -> Result<()> {
    ensure!(
        path.is_absolute() && path.file_name().is_some(),
        crate::language::msg(crate::language::Msg::LegacyCheckTheAppLocation)
    );
    for p in path.ancestors() {
        ensure!(
            portable::directory(p)?,
            crate::language::msg(crate::language::Msg::PlacementFolderMissingCheckTheConnection)
        )
    }
    Ok(())
}
fn inspect(path: &Path) -> Result<Manifest> {
    checked(path)?;
    ensure!(
        !path.join(".unpm-transaction").try_exists()?,
        crate::language::msg(crate::language::Msg::PlacementUpdatePendingUseTheBundledUnpm)
    );
    Manifest::load(path).context(crate::language::msg(
        crate::language::Msg::PlacementSelectTheFolderContainingUnPackage,
    ))
}
fn validate(r: &Install) -> Result<Manifest> {
    let current = inspect(&r.path)?;
    ensure!(
        Some(&current) == r.manifest.as_ref(),
        crate::language::msg(crate::language::Msg::PlacementInstallationChangedRegisterItAgain)
    );
    Ok(current)
}
impl Index {
    fn load(base: &Path) -> Result<Self> {
        let path = base.join("library-v1.json");
        if !path.try_exists()? {
            return Ok(Self::default());
        }
        let mut entries: Vec<Entry> =
            serde_json::from_slice(&fs::read(path)?).context(crate::language::msg(
                crate::language::Msg::PlacementCannotReadRegistrationsOriginalDataPreserved,
            ))?;
        let mut last = entries.iter().map(|e| e.id).max().unwrap_or_default();
        for r in &mut entries {
            if r.id == 0 {
                last = last.checked_add(1).context(crate::language::msg(
                    crate::language::Msg::PlacementRegistrationLimitReached,
                ))?;
                r.id = last;
            }
        }
        let data = Self { last, entries };
        let mut ids = std::collections::HashSet::new();
        let mut paths = std::collections::HashSet::new();
        for r in &data.entries {
            ensure!(
                r.id > 0
                    && r.id <= data.last
                    && ids.insert(r.id)
                    && r.path.is_absolute()
                    && paths.insert(&r.path),
                crate::language::msg(
                    crate::language::Msg::PlacementDuplicateOrInvalidRegistrations
                )
            )
        }
        Ok(data)
    }
    fn change<T>(base: &Path, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        fs::create_dir_all(base)?;
        ensure!(
            portable::directory(base)?,
            crate::language::msg(crate::language::Msg::PlacementInvalidSaveLocation)
        );
        let guard = fs::File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(base.join("library.lock"))?;
        guard.try_lock().context(crate::language::msg(
            crate::language::Msg::PlacementAnotherWindowIsChangingTheLibrary,
        ))?;
        let mut data = Self::load(base)?;
        let before = data.entries.clone();
        let result = f(&mut data)?;
        if before == data.entries {
            return Ok(result);
        }
        let mut tmp = tempfile::NamedTempFile::new_in(base)?;
        serde_json::to_writer_pretty(&mut tmp, &data.entries)?;
        tmp.flush()?;
        tmp.as_file().sync_all()?;
        tmp.persist(base.join("library-v1.json"))?;
        Ok(result)
    }
    fn register(base: &Path, path: &Path, expected: &Manifest) -> Result<u32> {
        checked(path)?;
        let path = path.canonicalize()?;
        ensure!(
            inspect(&path)? == *expected,
            crate::language::msg(
                crate::language::Msg::PlacementInstallationChangedDuringVerification
            )
        );
        expected.verify(&path)?;
        Self::change(base, |data| {
            if let Some(r) = data.entries.iter_mut().find(|r| r.path == path) {
                ensure!(
                    r.product == expected.id,
                    crate::language::msg(
                        crate::language::Msg::PlacementProductDiffersFromRegisteredProduct
                    )
                );
                r.version = expected.version.clone();
                r.digest = expected.executable_digest()?.to_owned();
                return Ok(r.id);
            }
            let counter_path = base.join("library-counter-v1");
            let stored = match fs::read_to_string(&counter_path) {
                Ok(s) => s.trim().parse::<u32>().unwrap_or(0),
                Err(_) => 0,
            };
            let next = data.last.max(stored).checked_add(1).context(crate::language::msg(
                crate::language::Msg::PlacementRegistrationLimitReached,
            ))?;
            data.last = next;
            let mut ctmp = tempfile::NamedTempFile::new_in(base)?;
            ctmp.write_all(next.to_string().as_bytes())?;
            ctmp.as_file().sync_all()?;
            ctmp.persist(&counter_path)?;
            data.entries.push(Entry {
                product: expected.id.clone(),
                id: data.last,
                path,
                pinned: false,
                version: expected.version.clone(),
                digest: expected.executable_digest()?.to_owned(),
            });
            Ok(data.last)
        })
    }
    fn edit(base: &Path, old: &Entry, forget: bool) -> Result<()> {
        Self::change(base, |data| {
            let i = data
                .entries
                .iter()
                .position(|e| e == old)
                .context(crate::language::msg(
                    crate::language::Msg::PlacementRegistrationChangedRefreshAndTryAgain,
                ))?;
            if forget {
                data.entries.remove(i);
            } else {
                data.entries[i].pinned = !old.pinned;
            }
            Ok(())
        })
    }
}
impl App {
    fn default_install_root(&self) -> PathBuf {
        self.base.join("Apps")
    }
    fn default_install_path(&self, directory: &str) -> Result<PathBuf> {
        let parent = self.default_install_root();
        fs::create_dir_all(&parent)?;
        let first = parent.join(directory);
        if !first.try_exists()? {
            return Ok(first);
        }
        for n in 2..=99 {
            let cand = parent.join(format!("{directory}-{n}"));
            if !cand.try_exists()? {
                return Ok(cand);
            }
        }
        anyhow::bail!(crate::language::msg(
            crate::language::Msg::PlacementDestinationExistsRegisterItInThe
        ))
    }
    fn choose(&mut self, path: PathBuf, existing: bool) -> Result<()> {
        let intent = if existing {
            if path.join(portable::META).try_exists()? {
                Intent::Register(inspect(&path)?)
            } else {
                un_packagemanager::legacy::check(&path)?;
                self.product = self
                    .shelf
                    .entries
                    .iter()
                    .position(|e| e.product.id == portable::PRODUCT)
                    .context(crate::language::msg(crate::language::Msg::PlacementFound210CheckThe))?;
                match self.feed_state_for(portable::PRODUCT) {
                    FeedState::Ready => {}
                    // Ask again once the releases are known.
                    state => {
                        if state != FeedState::Checking {
                            self.feed_for(portable::PRODUCT.to_owned())?;
                        }
                        self.os.migrate = Some(path);
                        self.record_notice(crate::language::msg(crate::language::Msg::HomeLookingSub));
                        return Ok(());
                    }
                }
                Intent::Migrate(
                    self.install_offer()
                        .context(crate::language::msg(
                            crate::language::Msg::PlacementFound210CheckThe,
                        ))?
                        .clone(),
                )
            }
        } else {
            let parent = path.parent().context(crate::language::msg(
                crate::language::Msg::PlacementParentFolderMissing,
            ))?;
            ensure!(
                portable::directory(parent)?,
                crate::language::msg(crate::language::Msg::PlacementParentFolderMissing)
            );
            for p in parent.ancestors() {
                ensure!(
                    portable::directory(p)?,
                    crate::language::msg(crate::language::Msg::LegacyCheckTheAppLocation)
                );
                ensure!(
                    !p.join(portable::META).try_exists()?,
                    crate::language::msg(
                        crate::language::Msg::PlacementCannotInstallInsideAnotherApp
                    )
                )
            }
            ensure!(
                !path.try_exists()?,
                crate::language::msg(
                    crate::language::Msg::PlacementDestinationExistsRegisterItInThe
                )
            );
            Intent::New(
                self.install_offer()
                    .context(crate::language::msg(
                        crate::language::Msg::PlacementNoInstallableVersionsOnThisChannel,
                    ))?
                    .clone(),
            )
        };
        let (post_spec, post_choice) = if matches!(intent, Intent::New(_)) {
            let spec = self
                .shelf
                .entries
                .get(self.product)
                .map(|e| e.product.post_process.clone())
                .unwrap_or_default();
            let choice = PostProcessChoice::defaults_for(&spec);
            (spec, choice)
        } else {
            (
                PostProcess::default(),
                PostProcessChoice::default(),
            )
        };
        self.pending = Some(Pending {
            path,
            intent,
            page: 0,
            post_spec,
            post_choice,
            remove_opts: unpm_engine::uninstall::UninstallOptions::default(),
            ledger_count: 0,
            storage: Default::default(),
        });
        Ok(())
    }
    fn confirm(&mut self) -> Result<()> {
        let Pending {
            path,
            intent,
            post_spec,
            post_choice,
            storage: choice, mut remove_opts,
            ..
        } = self.pending.take().context(crate::language::msg(
            crate::language::Msg::PlacementSelectAgain,
        ))?;
        let base = self.base.clone();
        match intent {
            Intent::Forget(entry) => {
                remove_opts.enforce_invariants();
                let plan = choice.plan()?;
                ensure!(
                    remove_opts.any_selected() || plan.is_some(),
                    crate::language::msg(crate::language::Msg::ViewRemoveNothingSelected)
                );
                let other_placements: Vec<PathBuf> = self
                    .rows
                    .iter()
                    .filter(|r| r.id != entry.id)
                    .map(|r| r.path.clone())
                    .collect();
                if remove_opts.move_to_trash || remove_opts.remove_side_effects || plan.is_some() {
                    self.spawn(ActionOrigin::Other, move || {
                        // R3-03: hold external placement lock across the entire uninstall,
                        // including Recycle Bin move after releasing in-dir `.unpm.lock`.
                        let _ext_lock = portable::placement_lock(&base, entry.id)?;
                        let lock_guard = if entry.path.is_dir() {
                            Some(portable::lock(&entry.path)?)
                        } else {
                            None
                        };
                        if remove_opts.move_to_trash {
                            storage::check_placement(&base, &entry, false)?;
                        }
                        if !remove_opts.any_selected() {
                            let p = plan.context("missing cache")?;
                            p.verify(&base, &entry)?;
                            p.erase()?;
                            return Ok((crate::language::msg(crate::language::Msg::CacheDone).into(), Some(entry.id)));
                        }
                        // R2-07: acquire placement lock BEFORE journal.start and only touch
                        // journal records through the lease returned by a successful start().
                        let journal = unpm_engine::journal::OperationJournal::new(&base);
                        let journal_lease = journal
                            .start(
                                entry.id,
                                unpm_engine::journal::OperationKind::Uninstall,
                                &entry.product,
                            )
                            .ok();
                        if remove_opts.move_to_trash {
                            if let Err(e) = un_packagemanager::uninstall::validate_target_only(
                                &base,
                                &entry.path,
                                &other_placements,
                            ) {
                                if let Some(ref lease) = journal_lease {
                                    let _ = journal.record_step(
                                        lease,
                                        "validate-trash",
                                        unpm_engine::journal::OperationPhase::StepFailed,
                                        Some(format!("{e:#}")),
                                    );
                                }
                                return Err(e);
                            }
                        }
                        let mut parts = Vec::new();
                        if let Some(p) = &plan { p.verify(&base, &entry)?; }
                        if remove_opts.remove_side_effects {
                            match un_packagemanager::post_process::cleanup_placement(
                                &base,
                                &entry.product,
                                entry.id,
                                &entry.path,
                            ) {
                                Ok(notes) => {
                                    if let Some(ref lease) = journal_lease {
                                        let _ = journal.record_step(
                                            lease,
                                            "cleanup-side-effects",
                                            unpm_engine::journal::OperationPhase::StepDone,
                                            None,
                                        );
                                    }
                                    if !notes.is_empty() {
                                        parts.push(notes.join(", "));
                                    }
                                }
                                Err(e) => {
                                    if let Some(ref lease) = journal_lease {
                                        let _ = journal.record_step(
                                            lease,
                                            "cleanup-side-effects",
                                            unpm_engine::journal::OperationPhase::StepFailed,
                                            Some(format!("{e:#}")),
                                        );
                                    }
                                    return Err(e);
                                }
                            }
                        }
                        if remove_opts.move_to_trash {
                            // Release placement lock and remove lockfile right before Shell Recycle Bin move.
                            drop(lock_guard);
                            let _ = fs::remove_file(entry.path.join(".unpm.lock"));
                            match un_packagemanager::uninstall::move_dir_to_recycle_bin(&entry.path) {
                                Ok(()) => {
                                    if let Some(ref lease) = journal_lease {
                                        let _ = journal.record_step(
                                            lease,
                                            "move-to-trash",
                                            unpm_engine::journal::OperationPhase::StepDone,
                                            None,
                                        );
                                    }
                                }
                                Err(e) => {
                                    if let Some(ref lease) = journal_lease {
                                        let _ = journal.record_step(
                                            lease,
                                            "move-to-trash",
                                            unpm_engine::journal::OperationPhase::StepFailed,
                                            Some(format!("{e:#}")),
                                        );
                                    }
                                    return Err(e);
                                }
                            }
                        } else {
                            drop(lock_guard);
                        }
                        if remove_opts.unregister {
                            if let Err(e) = Index::edit(&base, &entry, true) {
                                if let Some(ref lease) = journal_lease {
                                    let _ = journal.record_step(
                                        lease,
                                        "unregister",
                                        unpm_engine::journal::OperationPhase::StepFailed,
                                        Some(format!("{e:#}")),
                                    );
                                }
                                return Err(e);
                            }
                            if let Some(ref lease) = journal_lease {
                                let _ = journal.record_step(
                                    lease,
                                    "unregister",
                                    unpm_engine::journal::OperationPhase::StepDone,
                                    None,
                                );
                            }
                        }
                        if let Some(ref lease) = journal_lease {
                            let _ = journal.record_step(
                                lease,
                                "done",
                                unpm_engine::journal::OperationPhase::Completed,
                                None,
                            );
                            let _ = journal.clear_if_completed(lease);
                        }
                        if remove_opts.unregister {
                            storage::Profile::forget(&base, entry.id)?;
                        }
                        if let Some(p) = plan {
                            let result = if remove_opts.move_to_trash { p.after_uninstall(&base, &entry) } else { p.erase() };
                            match result {
                                Ok(()) => parts.push(crate::language::msg(crate::language::Msg::CacheDone).to_owned()),
                                Err(err) => parts.push(format!("{} ({err:#})", crate::language::msg(crate::language::Msg::CachePartial))),
                            }
                        }
                        let summary_msg = match (remove_opts.move_to_trash, remove_opts.unregister) {
                            (true, true) => crate::language::msg(
                                crate::language::Msg::PlacementTrashedAndRemoved,
                            ),
                            (true, false) => crate::language::msg(
                                crate::language::Msg::PlacementTrashedOnly,
                            ),
                            (false, true) => crate::language::msg(
                                crate::language::Msg::PlacementRemovedFromLibraryAppAndSettings,
                            ),
                            (false, false) => "",
                        };
                        if !summary_msg.is_empty() {
                            parts.push(summary_msg.into());
                        }
                        Ok((parts.join(" / "), None))
                    })?;
                    self.notice = crate::language::msg(crate::language::Msg::ViewRemoveHeading).into();
                } else {
                    Index::edit(&base, &entry, true)?;
                    storage::Profile::forget(&base, entry.id)?;
                    self.selected = None;
                    self.reload()?;
                    self.notice = crate::language::msg(
                        crate::language::Msg::PlacementRemovedFromLibraryAppAndSettings,
                    )
                    .into();
                }
            }
            Intent::Register(m) => {
                self.spawn(ActionOrigin::Other, move || {
                    let id = Index::register(&base, &path, &m)?;
                    Ok((
                        crate::language::format(
                            crate::language::Msg::RegistrationComplete,
                            &[("name", &label(&path).to_string())],
                        ),
                        Some(id),
                    ))
                })?;
                self.notice = crate::language::msg(
                    crate::language::Msg::PlacementVerifyingFilesForRegistration,
                )
                .into();
            }
            Intent::Migrate(offer) => {
                let src = self.source.clone();
                let channel = self.install_channel;
                self.spawn(ActionOrigin::Other, move || {
                    verify_offer(&src, &offer)?;
                    let m = un_packagemanager::legacy::migrate(&path, &src, &offer)?;
                    channels::save(&path, channel).context(crate::language::msg(
                        crate::language::Msg::PlacementMigratedCouldNotSaveTheChannel,
                    ))?;
                    let id = Index::register(&base, &path, &m).context(crate::language::msg(
                        crate::language::Msg::PlacementMigratedRegisterAgainInTheLibrary,
                    ))?;
                    Ok((
                        crate::language::format(
                            crate::language::Msg::MigrationComplete,
                            &[("version", &m.version.to_string())],
                        ),
                        Some(id),
                    ))
                })?;
                self.notice =
                    crate::language::msg(crate::language::Msg::PlacementVerifyingMigrationPackage)
                        .into();
            }
            Intent::New(offer) => {
                let profile = storage::Profile::from_listing(self.shelf.entries.iter().find(|e| e.product.id == offer.product()));
                if let Some(entry) = self.shelf.entries.iter().find(|e| e.product.id == offer.policy.id) {
                    unpm_engine::first_run::check_min_unpm(
                        entry.product.min_unpm().as_ref(),
                        &manager::current(),
                    )
                    .map_err(|e| anyhow::anyhow!("{e}"))?;
                }
                let src = self.source.clone();
                let channel = if offer.prerelease { Channel::Preview } else { self.install_channel };
                let prod_name = self.shelf.title(&offer.policy.id).to_owned();
                self.spawn_with_progress(ActionOrigin::Install, move |cancel, on_progress| {
                    for dir in path
                        .parent()
                        .context(crate::language::msg(
                            crate::language::Msg::PlacementDestinationMissing,
                        ))?
                        .ancestors()
                    {
                        ensure!(
                            portable::directory(dir)? && !dir.join(portable::META).try_exists()?,
                            crate::language::msg(crate::language::Msg::PlacementDestinationChanged)
                        )
                    }
                    verify_offer(&src, &offer)?;
                    let m = portable::install_new_with_progress(
                        &path,
                        &src,
                        &offer,
                        Some(cancel),
                        on_progress,
                    )?;
                    #[cfg(feature = "rehearsal")]
                    if m.id == portable::PRODUCT && matches!(src, Source::Directory(_)) {
                        trial_config(&path).context(crate::language::msg(
                            crate::language::Msg::PlacementInstalledCouldNotCreateTestSettings,
                        ))?;
                    }
                    channels::save(&path, channel).context(crate::language::msg(
                        crate::language::Msg::PlacementInstalledCouldNotSaveTheChannel,
                    ))?;
                    let id = Index::register(&base, &path, &m).context(crate::language::msg(
                        crate::language::Msg::PlacementInstalledRegisterAgainInTheLibrary,
                    ))?;
                    profile.save(&base, id, &path)?;
                    let mut summary = crate::language::format(
                        crate::language::Msg::InstallationComplete,
                        &[("name", &label(&path).to_string())],
                    );
                    if post_spec.has_visible_actions() {
                        match un_packagemanager::post_process::apply(
                            &base,
                            &m.id,
                            &prod_name,
                            id,
                            &path,
                            &m.executable()?,
                            &post_spec,
                            post_choice,
                        ) {
                            Ok(notes) if !notes.is_empty() => {
                                summary = format!("{summary} ({})", notes.join(", "));
                            }
                            Ok(_) => {}
                            Err(e) => {
                                summary = format!("{summary} (post-process: {e:#})");
                            }
                        }
                    }
                    Ok((summary, Some(id)))
                })?
            }
        }
        Ok(())
    }
}
