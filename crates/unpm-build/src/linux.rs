//! Reproducible GNU/Linux x86_64 archives for standalone manager installations.
use crate::{
    Artifact, Version,
    members::{self, MAX_BYTES as LIMIT},
    versioning::canonical,
};
use anyhow::{Result, ensure};
use flate2::{Compression, GzBuilder, bufread::GzDecoder};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::File,
    io::{self, BufReader, Read, Seek},
    path::Path,
};

/// Explicit file list; `/` puts a file into a folder. Executables receive 0755 and other files 0644.
pub struct LinuxPackage<'a> {
    pub id: &'a str,
    pub version: Version,
    pub files: &'a [&'a str],
    pub executables: &'a [&'a str],
}

fn digest(mut f: impl Read) -> Result<[u8; 32]> {
    let mut h = Sha256::new();
    io::copy(&mut f, &mut h)?;
    Ok(h.finalize().into())
}

impl LinuxPackage<'_> {
    fn layout(&self) -> Result<BTreeMap<&str, u32>> {
        ensure!(
            canonical(&self.version)
                && self.id.len() <= 64
                && self.id.starts_with(|c: char| c.is_ascii_lowercase())
                && self
                    .id
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-'),
            "invalid id or version"
        );
        ensure!(
            (1..=members::MAX_FILES).contains(&self.files.len()) && !self.executables.is_empty(),
            "invalid file count"
        );
        members::check_names(self.files.iter().copied(), false).map_err(anyhow::Error::msg)?;
        let mut files = BTreeMap::new();
        for &n in self.files {
            ensure!(
                n.split('/').all(|part| part.len() <= 100)
                    && !matches!(n, "un-package.json" | "un-packagemanager")
                    && files.insert(n, 0o644).is_none(),
                "invalid or duplicate file: {n}"
            );
        }
        for &n in self.executables {
            ensure!(
                files.insert(n, 0o755) == Some(0o644),
                "missing or duplicate executable: {n}"
            );
        }
        Ok(files)
    }
    /// Verify exact members, types, modes, size limits and the gzip trailer.
    pub fn verify(&self, path: &Path) -> Result<()> {
        self.inspect(path, None)
    }
    fn inspect(&self, path: &Path, expected: Option<&BTreeMap<&str, [u8; 32]>>) -> Result<()> {
        let mut files = self.layout()?;
        let file = File::open(path)?;
        ensure!(file.metadata()?.len() <= LIMIT, "oversize archive");
        let mut ar = tar::Archive::new(GzDecoder::new(BufReader::new(file)).take(LIMIT + 1));
        let prefix = format!("{}-{}/", self.id, self.version);
        for entry in ar.entries()?.raw(true) {
            let mut e = entry?;
            let name = std::str::from_utf8(&e.path_bytes())?
                .strip_prefix(&prefix)
                .ok_or_else(|| anyhow::anyhow!("wrong root"))?
                .to_owned();
            ensure!(
                e.header().entry_type().is_file()
                    && files.remove(name.as_str()) == Some(e.header().mode()?)
                    && e.size() <= LIMIT,
                "unexpected member: {name}"
            );
            let actual = digest(&mut e)?;
            if let Some(hashes) = expected {
                ensure!(
                    hashes.get(name.as_str()) == Some(&actual),
                    "contents changed: {name}"
                );
            }
        }
        ensure!(files.is_empty(), "missing files");
        let mut tail = ar.into_inner();
        let mut buf = [0; 8192];
        loop {
            let n = tail.read(&mut buf)?;
            if n == 0 {
                break;
            }
            ensure!(buf[..n].iter().all(|x| *x == 0), "trailing data");
        }
        ensure!(
            tail.limit() > 0 && tail.into_inner().into_inner().read(&mut buf)? == 0,
            "oversize or trailing stream"
        );
        Ok(())
    }
    /// Build in a clean stage. Neither user state nor a manager binary is injected.
    pub fn build(&self, stage: &Path, out: &Path) -> Result<Artifact> {
        let files = self.layout()?;
        ensure!(
            stage.symlink_metadata()?.is_dir()
                && out.symlink_metadata()?.is_dir()
                && members::list(stage)? == members::expected_list(files.keys().copied()),
            "invalid staging area"
        );
        let prefix = format!("{}-{}", self.id, self.version);
        let path = out.join(format!("{prefix}-linux-x86_64.tar.gz"));
        ensure!(!path.try_exists()?, "output already exists");
        let tmp = tempfile::NamedTempFile::new_in(out)?;
        let gz = GzBuilder::new()
            .mtime(0)
            .operating_system(255)
            .write(tmp.as_file(), Compression::default());
        let mut tar = tar::Builder::new(gz);
        let mut hashes = BTreeMap::new();
        let mut remaining = LIMIT;
        for (n, mode) in files {
            let p = stage.join(n);
            let meta = p.symlink_metadata()?;
            ensure!(
                meta.is_file() && meta.len() <= remaining,
                "invalid file: {n}"
            );
            let mut source = File::open(p)?;
            let hashed = digest(&mut source)?;
            source.rewind()?;
            remaining -= meta.len();
            let mut header = tar::Header::new_ustar();
            header.set_path(format!("{prefix}/{n}"))?;
            header.set_size(meta.len());
            header.set_mode(mode);
            header.set_uid(0);
            header.set_gid(0);
            header.set_mtime(0);
            header.set_entry_type(tar::EntryType::Regular);
            header.set_cksum();
            // The check below fails if the file changed after it was hashed.
            tar.append(&header, source.take(meta.len()))?;
            hashes.insert(n, hashed);
        }
        tar.into_inner()?.finish()?.sync_all()?;
        self.inspect(tmp.path(), Some(&hashes))?;
        let sha256 = hex::encode(digest(tmp.reopen()?)?);
        tmp.persist_noclobber(&path)?;
        Ok(Artifact {
            path,
            sha256,
            tag: self.version.to_string(),
            prerelease: !self.version.pre.is_empty(),
        })
    }
}

#[cfg(test)]
use std::fs;

#[test]
fn linux_reproducible() -> Result<()> {
    let a = tempfile::tempdir()?;
    let b = tempfile::tempdir()?;
    let c = tempfile::tempdir()?;
    for n in ["app", "LICENSE"] {
        fs::write(a.path().join(n), n)?
    }
    let mut p = LinuxPackage {
        id: "app",
        version: "1.0.0-alpha.1".parse()?,
        files: &["app", "LICENSE"],
        executables: &["app"],
    };
    let x = p.build(a.path(), b.path())?;
    ensure!(p.build(a.path(), b.path()).is_err());
    p.files = &["LICENSE", "app"];
    ensure!(x.sha256 == p.build(a.path(), c.path())?.sha256);
    p.executables = &["LICENSE"];
    ensure!(p.verify(&x.path).is_err());
    p.executables = &["../oops"];
    ensure!(p.verify(&x.path).is_err());
    p.executables = &["app"];
    fs::write(a.path().join("key"), b"private")?;
    ensure!(p.build(a.path(), tempfile::tempdir()?.path()).is_err());
    let mut corrupt = fs::read(&x.path)?;
    corrupt.push(1);
    fs::write(&x.path, corrupt)?;
    ensure!(p.verify(&x.path).is_err());
    Ok(())
}

#[test]
fn linux_folders() -> Result<()> {
    let (a, b) = (tempfile::tempdir()?, tempfile::tempdir()?);
    let deep = format!("models/{}/{}", "d".repeat(80), "f".repeat(90));
    fs::create_dir_all(a.path().join(&deep).parent().unwrap())?;
    for n in ["app", "libstdc++.so.6", &deep] {
        fs::write(a.path().join(n), n)?
    }
    let p = LinuxPackage {
        id: "app",
        version: "1.0.0".parse()?,
        files: &["app", "libstdc++.so.6", &deep],
        executables: &["app"],
    };
    p.verify(&p.build(a.path(), b.path())?.path)
}
