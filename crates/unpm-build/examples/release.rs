//! Package a Windows app. Replace the sample identity and staged files together.
use std::path::PathBuf;
use unpm_build::{Manager, Package};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut a = std::env::args().skip(1);
    let stage = PathBuf::from(a.next().ok_or("expected staging directory")?);
    let out = PathBuf::from(a.next().ok_or("expected output directory")?);
    let exe = PathBuf::from(a.next().ok_or("expected manager exe")?);
    let sha = a.next().ok_or("expected pinned manager SHA-256")?;
    let manager_version = a.next().ok_or("expected manager version")?.parse()?;
    let version = a.next().ok_or("expected product version")?.parse()?;
    if a.next().is_some() {
        return Err("unexpected argument after product version".into());
    }
    let pkg = Package {
        id: "sample-app",
        repository: "example/sample-app",
        target: "x86_64-pc-windows-msvc",
        version,
        manager: Manager {
            exe: &exe,
            version: manager_version,
            sha256: &sha,
        },
        files: &["sample-app.exe", "LICENSE", "THIRD_PARTY_NOTICES.md"],
    };
    let asset = pkg.build(&stage, &out)?;
    println!("{} {} {}", asset.tag, asset.path.display(), asset.sha256);
    Ok(())
}
