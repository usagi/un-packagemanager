use std::{env, path::PathBuf, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=box.ico");
    println!("cargo:rerun-if-env-changed=RC");
    if env::var("TARGET").unwrap() != "x86_64-pc-windows-msvc" {
        return;
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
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
