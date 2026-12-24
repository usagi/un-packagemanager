//! Build the UNVET package from a clean staging directory.
use anyhow::{Context, Result, ensure};
use std::path::PathBuf;
use un_packagemanager::portable::*;

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1).peekable();
    #[allow(unexpected_cfgs)]
    #[cfg(feature = "rehearsal")]
    if args.peek().is_some_and(|a| a == "--recover-all") {
        args.next();
        ensure!(args.next().is_none(), "unexpected argument");
        let mut errors = 0;
        for (path, result) in recover_all()? {
            if let Err(e) = result {
                eprintln!("{}: {e:#}", path.display());
                errors += 1;
            } else {
                println!("OK {}", path.display());
            }
        }
        ensure!(errors == 0, "{errors} unresolved");
        return Ok(());
    }
    #[allow(unexpected_cfgs)]
    #[cfg(feature = "rehearsal")]
    if args.peek().is_some_and(|a| a == "--recover") {
        args.next();
        let root = PathBuf::from(args.next().context("ROOT")?);
        ensure!(
            root.is_absolute() && args.next().is_none(),
            "absolute ROOT required"
        );
        return recover(&root);
    }
    #[allow(unexpected_cfgs)]
    #[cfg(feature = "rehearsal")]
    if args
        .peek()
        .is_some_and(|a| a == "--apply" || a == "--migrate-210")
    {
        let update = args.peek().unwrap() == "--apply";
        args.next();
        let root = PathBuf::from(args.next().context("ROOT")?);
        let releases = PathBuf::from(args.next().context("RELEASES")?);
        ensure!(releases.is_absolute(), "absolute RELEASES required");
        let tag = args.next().context("TAG")?;
        let src = Source::Directory(releases);
        let offer = src
            .offers()?
            .into_iter()
            .find(|o| tag == o.tag.as_str())
            .context("missing tag")?;
        if update {
            ensure!(
                root.is_absolute() && args.next().is_none(),
                "absolute ROOT required"
            );
            return apply(&root, &Manifest::load(&root)?, &src, &offer);
        }
        let fault = args.next();
        ensure!(args.next().is_none(), "unexpected argument");
        let m = match fault {
            None => un_packagemanager::legacy::migrate(&root, &src, &offer)?,
            Some(f) if f == "--fail-after-dll" => {
                un_packagemanager::legacy::fail_after_backup(&root, &src, &offer)?
            }
            Some(f) if f == "--fail-after-install" => {
                un_packagemanager::legacy::fail_after_install(&root, &src, &offer)?
            }
            _ => anyhow::bail!("bad option"),
        };
        println!("{}", m.version);
        return Ok(());
    }
    if args.peek().is_some_and(|a| a == "--next-version") {
        let mut args = std::env::args().skip(2);
        let bump = args.next().context("expected major|minor|patch")?;
        let stage = args
            .next()
            .context("expected experimental|alpha|beta|rc|stable")?;
        let history = args
            .map(|v| v.strip_prefix('v').unwrap_or(&v).parse())
            .collect::<Result<Vec<semver::Version>, _>>()?;
        let v = unpm_plan::versioning::next(&history, &bump, &stage).map_err(anyhow::Error::msg)?;
        println!(
            "{}",
            serde_json::json!({"version":v,"tag":v.to_string(),"prerelease":!v.pre.is_empty()})
        );
        return Ok(());
    }
    if args.peek().is_some_and(|a| a == "--verify-release") {
        args.next();
        let tag = args
            .next()
            .context("missing tag")?
            .into_string()
            .map_err(|_| anyhow::anyhow!("invalid tag"))?;
        let version = tag.strip_prefix('v').unwrap_or(&tag).parse()?;
        let candidate = args.next().map(PathBuf::from);
        ensure!(args.next().is_none(), "unexpected arguments");
        let offer = Source::Github
            .offers()?
            .into_iter()
            .find(|o| o.version == version && o.tag == tag)
            .context("no matching immutable asset with SHA-256")?;
        if let Some(file) = candidate {
            ensure!(
                file.file_name().and_then(|n| n.to_str()) == Some(filename(&version).as_str())
                    && hash(&file)? == offer.sha256(),
                "published asset differs from local candidate"
            );
        }
        let m = Source::Github.verify_package(&offer, tempfile::tempdir()?.path())?;
        println!(
            "VERIFIED {} {} {} UNPM {} SHA256={}",
            PRODUCT,
            m.version,
            TARGET,
            m.manager,
            offer.sha256()
        );
        return Ok(());
    }
    let stage =
        PathBuf::from(args.next().context("usage: unpm-pack STAGE OUTPUT.zip")?).canonicalize()?;
    let output = PathBuf::from(args.next().context("missing output path")?);
    ensure!(args.next().is_none(), "unexpected arguments");
    let root = stage
        .file_name()
        .and_then(|n| n.to_str())
        .context("invalid staging name")?;
    let version = semver::Version::parse(
        root.strip_prefix("unvet-")
            .context("expected unvet-VERSION")?,
    )?;
    ensure!(
        output.file_name().and_then(|n| n.to_str()) == Some(filename(&version).as_str()),
        "output name mismatch"
    );
    ensure!(
        !output.try_exists()?,
        "output already exists, use a new output directory"
    );
    ensure!(version.build.is_empty(), "build metadata is not supported");
    let manager = std::env::current_exe()?.with_file_name(MANAGER);
    let pin = hash(&manager)?;
    let pkg = unpm_build::Package {
        id: PRODUCT,
        repository: REPO,
        target: TARGET,
        files: product_files(stage.join(WEB_DLL).try_exists()?),
        version,
        manager: unpm_build::Manager {
            exe: &manager,
            version: env!("CARGO_PKG_VERSION").parse()?,
            sha256: &pin,
        },
    };
    let dir = std::path::absolute(&output)?;
    let dir = dir.parent().context("missing parent")?;
    let asset = if pkg.version.pre.contains(".test.") {
        pkg.rehearsal(&stage, dir)?
    } else {
        pkg.build(&stage, dir)?
    };
    println!("UNPM_SHA256={}", asset.sha256);
    Ok(())
}
