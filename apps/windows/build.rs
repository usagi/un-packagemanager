use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=box.ico");
    println!("cargo:rerun-if-changed=shim.rs");
    println!("cargo:rerun-if-env-changed=RC");
    if env::var("TARGET").unwrap() != "x86_64-pc-windows-msvc" {
        return;
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let rustc = env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let shim_out = out.join("unpm-shim.exe");
    let mut cmd = Command::new(rustc);
    cmd.args([
        "--edition=2024",
        "--target",
        "x86_64-pc-windows-msvc",
        "-C",
        "opt-level=s",
        "-C",
        "panic=abort",
        "-C",
        "strip=symbols",
        "-C",
        "link-arg=/Brepro",
        // Run on PCs without the Visual C++ runtime, like the main program.
        "-C",
        "target-feature=+crt-static",
        "--remap-path-prefix",
    ])
    .arg(format!("{}=/build/unpm", manifest_dir.display()));
    if let Some(profile) = env::var_os("USERPROFILE") {
        cmd.arg("--remap-path-prefix")
            .arg(format!("{}=/build", PathBuf::from(profile).display()));
    }
    cmd.arg("-o").arg(&shim_out).arg(manifest_dir.join("shim.rs"));
    assert!(
        cmd.status().expect("rustc required to build unpm-shim.exe").success(),
        "failed to compile unpm-shim.exe"
    );
    let script = out.join("icon.rc");
    let resource = out.join("icon.res");
    std::fs::write(&script, "1 ICON \"box.ico\"\r\n").unwrap();
    let rc = env::var_os("RC").map(PathBuf::from).unwrap_or_else(|| {
        if let Some(base) = env::var_os("ProgramFiles(x86)") {
            let kits = PathBuf::from(base).join("Windows Kits/10/bin");
            if let Ok(dirs) = kits.read_dir() {
                if let Some(path) = dirs
                    .flatten()
                    .map(|e| e.path().join("x64/rc.exe"))
                    .filter(|p| p.is_file())
                    .max()
                {
                    return path;
                }
            }
        }
        "rc.exe".into()
    });
    assert!(
        Command::new(rc)
            .args(["/nologo", "/fo"])
            .arg(&resource)
            .arg(script)
            .status()
            .expect("Windows SDK rc.exe required")
            .success()
    );
    println!(
        "cargo:rustc-link-arg-bin=un-packagemanager={}",
        resource.display()
    );
}
