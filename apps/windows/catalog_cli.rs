//! Developer preflight. No installation, cache changes or GitHub writes.
use anyhow::{Context, Result, bail, ensure};
use catalog::*;
use std::{io::Read, path::Path, time::Duration};
use un_packagemanager::catalog;

fn read(root: &Path, path: &str, max: u64) -> Result<Vec<u8>> {
    let p = root.join(path).canonicalize()?;
    ensure!(
        p.starts_with(root) && p.is_file(),
        "invalid local path {path}"
    );
    let mut data = vec![];
    std::fs::File::open(p)?
        .take(max + 1)
        .read_to_end(&mut data)?;
    ensure!(data.len() <= max as usize, "oversize {path}");
    Ok(data)
}
fn main() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("check") if (3..=4).contains(&args.len()) => {
            let repo = &args[1];
            ensure!(repo_ok(repo), "invalid repository");
            let root = Path::new(&args[2]).canonicalize()?;
            let p = Product::parse(&read(&root, FILE, MAX_DOC)?)?;
            p.check_origin(repo)?;
            for media in &p.media {
                media.verify(&read(&root, &media.path, MAX_IMAGE)?)?;
            }
            if let Some(zip) = args.get(3) {
                p.verify_zip(repo, Path::new(zip))?;
            }
            println!(
                "OK {} media={} zip={}",
                p.id,
                p.media.len(),
                args.len() == 4
            );
        }
        Some("discover") if args.len() == 1 => {
            let agent: ureq::Agent = ureq::Agent::config_builder()
                .https_only(true)
                .max_redirects(0)
                .timeout_global(Some(Duration::from_secs(15)))
                .build()
                .into();
            let entries = discover(|url, max| {
                let mut r = agent
                    .get(url)
                    .header("User-Agent", "UNPackageManager")
                    .call()
                    .context("catalog GET")?;
                ensure!(r.status() == 200, "unexpected HTTP status {}", r.status());
                Ok(r.body_mut().with_config().limit(max).read_to_vec()?)
            })?;
            println!("{}", serde_json::to_string_pretty(&entries)?);
        }
        _ => bail!("unpm-catalog check OWNER/REPO ROOT [ZIP] | discover"),
    }
    Ok(())
}
