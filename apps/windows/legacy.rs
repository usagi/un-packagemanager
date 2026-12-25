//! Exact Windows x64 UNVET 2.1.0 release, ZIP SHA-256
//! c20fb41eff52a299fdbd287ff690da5f59529110e54b0d39901393a6b136f48c.
use crate::portable::*;
use anyhow::{Context, Result, bail, ensure};
use std::{fs, path::Path};

const OLD: [(&str, &str); 10] = [
    (
        "LICENSE",
        "3177b3683d595a7bc5e9d32703d484801cedb04de66bf951d6c6c0c0599b8c41",
    ),
    (
        "NPClient.dll",
        "77249584b074ceff89d7c42a64f19ee737b3b97425ac1d362089ce65ca2796f4",
    ),
    (
        "NPClient64.dll",
        "a046b1ae4e5abac74b74d5a1908a1ff9eea06082b84202e29795071b1e0b5f8f",
    ),
    (
        "README.md",
        "95e07830c9f5c9097548ab2fbb50f8e6289eff4f38e39e8fa792e13114582e55",
    ),
    (
        "THIRD_PARTY_NOTICES.md",
        "6b96ae482806df5a474cbce74e000a57a35bab886bf64a853496b8b3a6f9ff33",
    ),
    (
        "TrackIR.exe",
        "a283b335e0fff832c89969049e869e882719bbb2dc6958e28a73e97688588fa2",
    ),
    (
        "unvet-cli.exe",
        "d6d114f4efd3c528950fee7f54d985a0c9fc01561740c6b6a7087eb7f96f4432",
    ),
    (
        "unvet-desktop.exe",
        "48b4f74e0cfe845be99eaa6a22bb784b0b0282a8f72d8b9696a6b40503636b16",
    ),
    (
        "unvet-uninstall-compatible-layers.exe",
        "19ec9cab1eb244a99da94b94db171fcc7efb8d8276779ea782e595ee23b46ef3",
    ),
    (
        "unvet_desktop_lib.dll",
        "da4d2c6d24c38e5a58410d02044f1b31b7ecd74c95772c2b27be4e2ae0bcaf1e",
    ),
];
/// UNVET 2.1.0, the only version that was installed without UNPM.
pub(crate) fn old_files() -> std::collections::BTreeMap<String, String> {
    OLD.into_iter().map(|(n, h)| (n.into(), h.into())).collect()
}
const BACKUP: &str = ".unpm-backup-2.1.0";

fn verify_old(dir: &Path) -> Result<()> {
    for (name, digest) in OLD {
        let path = dir.join(name);
        ensure!(
            regular(&path)? && hash(&path)? == digest,
            crate::language::format(
                crate::language::Msg::LegacyMismatch,
                &[("name", &name.to_string())]
            )
        );
    }
    Ok(())
}

pub fn check(root: &Path) -> Result<()> {
    ensure!(
        root.is_absolute() && root.file_name().is_some(),
        crate::language::msg(crate::language::Msg::LegacySelectTheUnvet210)
    );
    for p in root.ancestors() {
        ensure!(
            directory(p)?,
            crate::language::msg(crate::language::Msg::LegacyCheckTheAppLocation)
        );
    }
    for name in [META, MANAGER, BACKUP, ".unpm-transaction"] {
        match fs::symlink_metadata(root.join(name)) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
            Ok(_) => bail!(crate::language::format(
                crate::language::Msg::LegacyOverwrite,
                &[("name", &name.to_string())]
            )),
        }
    }
    verify_old(root)
}

pub fn migrate(root: &Path, source: &Source, offer: &Offer) -> Result<Manifest> {
    execute(root, source, offer, |_| Ok(()))
}

#[cfg(feature = "rehearsal")]
pub fn fail_after_backup(root: &Path, source: &Source, offer: &Offer) -> Result<Manifest> {
    execute(root, source, offer, |_| bail!("injected after DLL backup"))
}

#[cfg(feature = "rehearsal")]
pub fn fail_after_install(root: &Path, source: &Source, offer: &Offer) -> Result<Manifest> {
    execute(root, source, offer, |count| {
        ensure!(count != 4, "injected after installing four files");
        Ok(())
    })
}

fn execute(
    root: &Path,
    source: &Source,
    offer: &Offer,
    after: impl Fn(usize) -> Result<()>,
) -> Result<Manifest> {
    check(root)?;
    let _lock = lock(root)?;
    ensure!(
        offer.version > semver::Version::new(2, 1, 0),
        crate::language::msg(crate::language::Msg::LegacyInvalidMigrationVersion)
    );
    let stage = tempfile::Builder::new()
        .prefix(".unpm-migrate-")
        .tempdir_in(root)?;
    let fresh = stage.path().join("new");
    fs::create_dir(&fresh)?;
    let next = source.verify_package(offer, &fresh)?;
    ensure!(
        !next.files.contains_key(WEB_DLL),
        crate::language::msg(crate::language::Msg::LegacySelectTheNativeVersion)
    );
    check(root)?;
    for (name, _) in OLD {
        fs::File::options()
            .write(true)
            .open(root.join(name))
            .with_context(|| {
                crate::language::format(
                    crate::language::Msg::LegacyClose,
                    &[("name", &name.to_string())],
                )
            })?;
    }
    recovery::run(root, old_files(), &next, stage, after)?;
    Ok(next)
}
