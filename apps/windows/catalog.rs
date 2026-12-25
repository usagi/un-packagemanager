//! Shared catalog with Windows ZIP inspection.
#[path = "catalog_data.rs"]
mod data;
use crate::portable::{MANAGER, META, Manifest, TARGET};
use anyhow::{Context, Result, ensure};
pub use data::*;
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, io::Read, path::Path};
use unpm_build::members::{MAX_BYTES as MAX_ZIP, MAX_META};
impl Product {
    pub fn verify_zip(&self, repo: &str, path: &Path) -> Result<()> {
        self.check_origin(repo)?;
        if self.id == crate::self_update::ID {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .context("filename")?;
            let v = name
                .strip_prefix("un-packagemanager-")
                .and_then(|s| s.strip_suffix("-windows-x86_64.zip"))
                .context(crate::language::msg(
                    crate::language::Msg::DiagnosticManagerFilename,
                ))?
                .parse()?;
            return crate::self_update::inspect_archive(&v, path);
        }
        let file = std::fs::File::open(path)?;
        ensure!(
            file.metadata()?.len() <= MAX_ZIP,
            crate::language::msg(crate::language::Msg::DiagnosticZipTooLarge)
        );
        let mut z = zip::ZipArchive::new(file)?;
        let pkg = self
            .platform
            .windows
            .as_ref()
            .context(crate::language::msg(
                crate::language::Msg::DiagnosticNoWindowsPackage,
            ))?;
        let names: BTreeSet<_> = pkg
            .files
            .iter()
            .map(String::as_str)
            .chain([MANAGER])
            .collect();
        ensure!(
            z.len() == names.len() + 1,
            crate::language::msg(crate::language::Msg::DiagnosticExtraOrMissingZipMember)
        );
        let mut seen = BTreeSet::new();
        let mut root = None;
        let mut manifest = None;
        let mut actual = std::collections::BTreeMap::new();
        let mut budget = MAX_ZIP;
        for i in 0..z.len() {
            let mut f = z.by_index(i)?;
            let full = f.name()?.into_owned();
            let (dir, name) = full.split_once('/').context(crate::language::msg(
                crate::language::Msg::DiagnosticMissingZipPrefix,
            ))?;
            ensure!(
                root.get_or_insert_with(|| dir.to_owned()) == dir
                    && seen.insert(name.to_owned())
                    && !f.is_symlink()
                    && f.is_file(),
                crate::language::msg(crate::language::Msg::DiagnosticInvalidZipMember)
            );
            if name == META {
                let mut raw = Vec::new();
                f.by_ref().take(MAX_META).read_to_end(&mut raw)?;
                ensure!(
                    raw.len() < MAX_META as usize,
                    crate::language::msg(crate::language::Msg::DiagnosticOversizeManifest)
                );
                manifest = Some(serde_json::from_slice::<Manifest>(&raw)?);
            } else {
                ensure!(names.contains(name), "unknown member {name}");
                let key = name.to_owned();
                let mut h = Sha256::new();
                let n = std::io::copy(&mut f.by_ref().take(budget + 1), &mut h)?;
                ensure!(
                    n <= budget && n == f.size(),
                    crate::language::msg(crate::language::Msg::DiagnosticInvalidMemberSize)
                );
                budget -= n;
                actual.insert(key, hex::encode(h.finalize()));
            }
        }
        let m = manifest.context(crate::language::msg(
            crate::language::Msg::DiagnosticMissingManifest,
        ))?;
        let prefix = format!("{}-{}", self.id, m.version);
        ensure!(
            repo_ok(repo)
                && matches!(m.schema, 2 | 3)
                && m.repository == repo
                && m.target == TARGET
                && m.id == self.id
                && m.version.build.is_empty()
                && m.files == actual
                && root.as_ref() == Some(&prefix),
            crate::language::msg(
                crate::language::Msg::DiagnosticPackageIdentityContentsOrDigestMismatch
            )
        );
        // An older UNPM skips schema 5. Below that it has to be told.
        ensure!(
            self.schema >= 5 || m.min_unpm <= self.min_unpm(),
            "use catalog schema 5, or [extensions] min-unpm = \"{}\"",
            m.min_unpm.map(|v| v.to_string()).unwrap_or_default()
        );
        ensure!(
            path.file_name().and_then(|s| s.to_str())
                == Some(&format!("{prefix}-windows-x86_64.zip")),
            crate::language::msg(crate::language::Msg::DiagnosticAssetNameMismatch)
        );
        Ok(())
    }
}
