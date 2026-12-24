//! Generic SSH package deployment over OpenSSH.
//! Transfers a local archive over stdin, verifies its SHA-256 digest on the
//! remote host, and extracts it into the requested destination directory.
use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};
use std::{
    fs::File,
    io::{self, Read, Write},
    path::Path,
    process::{Command, Stdio},
};

fn valid_host(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-@".contains(&b))
}

fn valid_remote_dir(s: &str) -> bool {
    s.starts_with('/')
        && s.len() <= 256
        && !s.contains("..")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"/._-".contains(&b))
}

fn sha256_file(path: &Path) -> Result<(String, u64)> {
    let mut f = File::open(path).with_context(|| format!("cannot open {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    let mut total = 0u64;
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        total += n as u64;
    }
    Ok((hex::encode(hasher.finalize()), total))
}

fn ssh_command(host: &str) -> Result<Command> {
    ensure!(valid_host(host), "invalid SSH host name");
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        let sys = std::env::var_os("SystemRoot").context("SystemRoot is not set")?;
        let mut c = Command::new(Path::new(&sys).join("System32/OpenSSH/ssh.exe"));
        // Clear inherited Win32-OpenSSH POSIX descriptor metadata when run inside SSH.
        c.env_remove("C28FC6F98A2C44ABBBD89D6A3037D0D9_POSIX_FD_STATE");
        c.creation_flags(0x08000000);
        c
    };
    #[cfg(unix)]
    let mut cmd = Command::new("/usr/bin/ssh");
    cmd.args([
        "-T",
        "-x",
        "-a",
        "-oBatchMode=yes",
        "-oStrictHostKeyChecking=yes",
        "-oUpdateHostKeys=no",
        "-oClearAllForwardings=yes",
        host,
    ]);
    Ok(cmd)
}

pub fn run(args: &[String]) -> Result<()> {
    match args {
        [host, op, archive, dest] if op == "deploy" => deploy(host, Path::new(archive), dest),
        _ => bail!("usage: un-packagemanager ssh HOST deploy ARCHIVE REMOTE_DIR"),
    }
}

pub fn deploy(host: &str, archive: &Path, dest: &str) -> Result<()> {
    ensure!(
        valid_remote_dir(dest),
        "REMOTE_DIR must be a safe absolute POSIX path"
    );
    let name = archive
        .file_name()
        .and_then(|s| s.to_str())
        .context("invalid archive filename")?;
    let is_tar = name.ends_with(".tar.gz") || name.ends_with(".tgz");
    let is_zip = name.ends_with(".zip");
    ensure!(is_tar || is_zip, "archive must be .tar.gz, .tgz or .zip");

    let (digest, size) = sha256_file(archive)?;
    let extract = if is_tar {
        "tar -xzf \"$tmp\" -C \"$dest\""
    } else {
        "unzip -qo \"$tmp\" -d \"$dest\""
    };
    let remote_script = format!(
        "set -eu; dest='{dest}'; expected='{digest}'; tmp=$(mktemp); trap 'rm -f \"$tmp\"' EXIT; \
         cat > \"$tmp\"; \
         actual=$(sha256sum \"$tmp\" | cut -d' ' -f1); \
         [ \"$actual\" = \"$expected\" ] || {{ echo 'sha256 mismatch' >&2; exit 1; }}; \
         mkdir -p \"$dest\"; {extract}; echo ok"
    );

    let mut child = ssh_command(host)?
        .arg(remote_script)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("failed to start ssh")?;

    {
        let mut stdin = child.stdin.take().context("missing ssh stdin")?;
        let mut src = File::open(archive)?;
        io::copy(&mut src, &mut stdin)?;
        stdin.flush()?;
    }

    let out = child.wait_with_output()?;
    if !out.status.success() {
        bail!(
            "remote deploy failed: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    println!(
        "{}",
        serde_json::json!({
            "host": host,
            "dest": dest,
            "bytes": size,
            "sha256": digest,
        })
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_host_and_remote_dir() {
        assert!(valid_host("lab1"));
        assert!(valid_host("user@192.168.1.10"));
        assert!(!valid_host("-oProxyCommand=bad"));
        assert!(!valid_host("host;rm -rf /"));
        assert!(valid_remote_dir("/opt/apps/demo"));
        assert!(!valid_remote_dir("relative/path"));
        assert!(!valid_remote_dir("/tmp/../etc"));
        assert!(!valid_remote_dir("/tmp/$(id)"));
    }
}
