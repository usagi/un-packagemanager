//! Linux package and catalog commands. No catalog entry can supply executable arguments.
use super::*;
use crate::catalog_data::{self as data, Product};
use std::time::Duration;
use unpm_build::{LinuxPackage, Version};

fn index() -> Result<Vec<data::Entry>> {
    let mut items = data::discover(|url, max| get(url, max, 0))?;
    items.retain(|e| e.product.platform.linux.is_some());
    Ok(items)
}
fn get(url: &str, limit: u64, redirects: u32) -> Result<Vec<u8>> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(redirects)
        .timeout_global(Some(Duration::from_secs(60)))
        .build()
        .into();
    let mut response = agent
        .get(url)
        .header("User-Agent", "UNPackageManager")
        .call()?;
    ensure!(
        response.status() == 200,
        crate::language::msg(crate::language::Msg::DiagnosticUnexpectedHttpStatus)
    );
    Ok(response
        .body_mut()
        .with_config()
        .limit(limit)
        .read_to_vec()?)
}
fn local(doc: &str) -> Result<Product> {
    let path = Path::new(doc);
    let p = Product::parse(&bounded(path, data::MAX_DOC)?)?;
    let dir = path
        .canonicalize()?
        .parent()
        .context(crate::language::msg(
            crate::language::Msg::DiagnosticCatalogRoot,
        ))?
        .to_owned();
    for m in &p.media {
        let f = dir.join(&m.path).canonicalize()?;
        ensure!(
            f.starts_with(&dir),
            crate::language::msg(crate::language::Msg::DiagnosticOutsideCatalogRoot)
        );
        m.verify(&bounded(&f, data::MAX_IMAGE)?)?;
    }
    Ok(p)
}
fn typed(p: &Product, v: &str, run: impl FnOnce(LinuxPackage) -> Result<()>) -> Result<()> {
    ensure!(
        p.id != crate::self_update::ID,
        crate::language::msg(crate::language::Msg::DiagnosticUseSelfUpdateForUnpm)
    );
    let pkg = p.platform.linux.as_ref().context(crate::language::msg(
        crate::language::Msg::DiagnosticNoLinuxPackage,
    ))?;
    let files: Vec<_> = pkg.files.iter().map(String::as_str).collect();
    let executables: Vec<_> = pkg.executables.iter().map(String::as_str).collect();
    run(LinuxPackage {
        id: &p.id,
        version: v.parse()?,
        files: &files,
        executables: &executables,
    })
}
fn compatible(p: &Product) -> Result<()> {
    ensure!(
        p.id != crate::self_update::ID,
        crate::language::msg(crate::language::Msg::DiagnosticUseSelfUpdateForUnpm)
    );
    let pkg = p.platform.linux.as_ref().context(crate::language::msg(
        crate::language::Msg::DiagnosticNoLinuxPackage,
    ))?;
    ensure!(
        data::LaunchMode::for_product(&p.id) == data::LaunchMode::AgentLink
            && FILES
                .iter()
                .filter(|n| **n != "ual-ops")
                .all(|n| pkg.files.iter().any(|s| s == n))
            && pkg.files.iter().all(|s| FILES.contains(&s.as_str()))
            && pkg.executables.len() == 1 + usize::from(pkg.files.iter().any(|n| n == "ual-ops"))
            && pkg.executables.iter().all(|s| mode(s) == 0o755),
        crate::language::msg(crate::language::Msg::DiagnosticUnsupportedServiceProfile)
    );
    Ok(())
}
fn place(root: &Path, p: &Product, v: &str, path: &Path, digest: &str) -> Result<()> {
    compatible(p)?;
    ensure!(
        root.is_absolute(),
        crate::language::msg(crate::language::Msg::DiagnosticAbsoluteRootRequired)
    );
    let lock = real_dir(root)?;
    lock.try_lock_shared()?;
    ensure!(
        !exists(&root.join(MARK))? && !exists(&root.join(service::INTENT))?,
        crate::language::msg(crate::language::Msg::DiagnosticMaintenanceInProgress)
    );
    ensure!(
        path.file_name() == Some(format!("{}-linux-x86_64.tar.gz", folder(v)?).as_ref()),
        crate::language::msg(crate::language::Msg::DiagnosticWrongFilename)
    );
    stage(
        root,
        v,
        path,
        digest,
        Some(
            p.platform
                .linux
                .as_ref()
                .context(crate::language::msg(
                    crate::language::Msg::DiagnosticNoLinuxPackage,
                ))?
                .files
                .iter()
                .any(|n| n == "ual-ops"),
        ),
    )
}
fn release(doc: &Value, v: &Version, name: &str) -> Result<(u64, String)> {
    ensure!(
        doc["draft"] == false
            && doc["prerelease"] == !v.pre.is_empty()
            && doc["tag_name"] == v.to_string(),
        crate::language::msg(crate::language::Msg::DiagnosticReleaseMismatch)
    );
    let mut matches = doc["assets"]
        .as_array()
        .context("assets")?
        .iter()
        .filter(|a| a["name"] == name);
    let asset = matches.next().context(crate::language::msg(
        crate::language::Msg::DiagnosticMissingPackage,
    ))?;
    let size = asset["size"].as_u64().context("size")?;
    let digest = asset["digest"]
        .as_str()
        .and_then(|s| s.strip_prefix("sha256:"))
        .context(crate::language::msg(
            crate::language::Msg::DiagnosticMissingReleaseDigest,
        ))?;
    ensure!(
        matches.next().is_none()
            && asset["state"] == "uploaded"
            && (1..=MAX).contains(&size)
            && hex::decode(digest)?.len() == 32,
        crate::language::msg(crate::language::Msg::DiagnosticInvalidReleaseAsset)
    );
    Ok((size, digest.to_owned()))
}
fn fetch(root: &Path, repo: &str, id: &str, v: &str) -> Result<()> {
    ensure!(
        root.is_absolute(),
        crate::language::msg(crate::language::Msg::DiagnosticAbsoluteRootRequired)
    );
    real_dir(root)?;
    let ver: Version = v.parse()?;
    ensure!(
        data::repo_ok(repo) && unpm_build::versioning::canonical(&ver),
        crate::language::msg(crate::language::Msg::DiagnosticInvalidRelease)
    );
    let e = index()?
        .into_iter()
        .find(|e| e.repo == repo && e.product.id == id)
        .context(crate::language::msg(
            crate::language::Msg::DiagnosticProductOrRepositoryMissing,
        ))?;
    compatible(&e.product)?;
    let filename = format!("{}-linux-x86_64.tar.gz", folder(v)?);
    let doc = get(
        &format!("https://api.github.com/repos/{repo}/releases/tags/{v}"),
        8 << 20,
        0,
    )?;
    let release_doc = serde_json::from_slice(&doc)?;
    let (size, digest) = release(&release_doc, &ver, &filename)?;
    let bytes = get(
        &format!("https://github.com/{repo}/releases/download/{v}/{filename}"),
        size,
        5,
    )?;
    ensure!(
        bytes.len() as u64 == size && hash(&bytes) == digest,
        crate::language::msg(crate::language::Msg::DiagnosticReleaseAssetMismatch)
    );
    real_dir(root)?;
    let d = tempfile::tempdir()?;
    let path = d.path().join(filename);
    create(&path, &bytes, 0o600)?;
    drop(bytes);
    place(root, &e.product, v, &path, &digest)
}

pub fn dispatch(args: &[String]) -> Result<()> {
    let words: Vec<_> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["catalog-discover"] => println!("{}", serde_json::to_string_pretty(&index()?)?),
        ["catalog-check", doc] => {
            let p = local(doc)?;
            ensure!(
                p.platform.linux.is_some(),
                crate::language::msg(crate::language::Msg::DiagnosticNoLinuxPackage)
            );
            println!("OK {}", p.id)
        }
        ["catalog-check", doc, v, file] if local(doc)?.id == crate::self_update::ID => {
            crate::self_update::inspect_archive(&v.parse()?, Path::new(file))?
        }
        ["catalog-check", doc, v, file] => typed(&local(doc)?, v, |p| {
            let path = Path::new(file);
            ensure!(
                path.file_name() == Some(format!("{}-{v}-linux-x86_64.tar.gz", p.id).as_ref()),
                crate::language::msg(crate::language::Msg::DiagnosticWrongAssetName)
            );
            p.verify(path)
        })?,
        ["catalog-build", doc, v, input, out] => typed(&local(doc)?, v, |p| {
            let a = p.build(Path::new(input), Path::new(out))?;
            println!("{}  {}", a.sha256, a.path.display());
            Ok(())
        })?,
        ["catalog-stage", root, doc, v, file, sha] => {
            place(Path::new(root), &local(doc)?, v, Path::new(file), sha)?
        }
        ["catalog-fetch", root, repo, id, v] => fetch(Path::new(root), repo, id, v)?,
        _ => bail!(
            "catalog-discover | catalog-check DOC [VERSION ARCHIVE] | catalog-build DOC VERSION INPUT OUTPUT | catalog-stage ROOT DOC VERSION ARCHIVE SHA256 | catalog-fetch ROOT OWNER/REPO ID VERSION"
        ),
    }
    Ok(())
}

#[test]
fn immutable_asset_only() {
    let v = "0.2.0-alpha.2".parse().unwrap();
    let mut r = json!({"tag_name":"0.2.0-alpha.2","immutable":true,"draft":false,"prerelease":true,"assets":[{"name":"file","size":3,"state":"uploaded","digest":format!("sha256:{}","a".repeat(64))}]});
    assert!(release(&r, &v, "file").is_ok());
    r["tag_name"] = json!("v0.2.0-alpha.2");
    assert!(release(&r, &v, "file").is_err());
    r["tag_name"] = json!("0.2.0-alpha.2");
    r["immutable"] = json!(false);
    assert!(release(&r, &v, "file").is_ok());
    r["draft"] = json!(true);
    assert!(release(&r, &v, "file").is_err());
    r["draft"] = json!(false);
    r["prerelease"] = json!(false);
    assert!(release(&r, &v, "file").is_err());
    r["prerelease"] = json!(true);
    let extra = r["assets"][0].clone();
    r["assets"].as_array_mut().unwrap().push(extra);
    assert!(release(&r, &v, "file").is_err());
}
