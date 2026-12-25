//! File names inside a package, and the limits every package must keep.
use std::{collections::BTreeMap, io, path::Path};

/// Largest archive, and largest sum of unpacked files. GitHub keeps one release file under 2 GiB.
pub const MAX_BYTES: u64 = 2 << 30;
/// Most product files in one package.
pub const MAX_FILES: usize = 1024;
/// Largest `un-package.json`.
pub const MAX_META: u64 = 1 << 20;
/// Longest path below the package root.
pub const MAX_PATH: usize = 200;
/// First UNPM that reads folders, `+`, and packages above [`OLD_MAX_BYTES`].
pub const EXTENDED_UNPM: semver::Version = semver::Version::new(2, 7, 0);
/// What UNPM before [`EXTENDED_UNPM`] accepts.
pub const OLD_MAX_BYTES: u64 = 128 << 20;
/// See [`OLD_MAX_BYTES`].
pub const OLD_MAX_FILES: usize = 128;
/// See [`OLD_MAX_BYTES`].
pub const OLD_MAX_META: u64 = 64 << 10;

fn component(s: &str) -> bool {
    let stem = s.split('.').next().unwrap_or_default().to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit());
    (1..=128).contains(&s.len())
        && !s.starts_with('.')
        && !s.ends_with('.')
        && !s.contains("..")
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-.+".contains(&b))
        && !device
}

/// A relative path such as `models/voice.onnx`: ASCII letters, digits and `_ - . +`, joined by `/`.
pub fn safe_path(name: &str) -> bool {
    name.len() <= MAX_PATH && name.split('/').all(component)
}

/// The folders that contain `name`, outermost first: `a/b/c` gives `a`, `a/b`.
pub fn parents(name: &str) -> impl DoubleEndedIterator<Item = &str> {
    name.match_indices('/').map(|(i, _)| &name[..i])
}

/// Check a complete list: safe paths, no repeats, and no name that is both a file and a folder.
/// The list may also hold the UNPM program and `un-package.json`. With `ignore_case`, names that differ only in case also clash, as they do on Windows.
pub fn check_names<'a>(names: impl IntoIterator<Item = &'a str>, ignore_case: bool) -> Result<(), String> {
    let key = |s: &str| if ignore_case { s.to_ascii_lowercase() } else { s.to_owned() };
    // Every spelling seen so far, and whether it is a folder.
    let mut seen: BTreeMap<String, (&str, bool)> = BTreeMap::new();
    let mut count = 0;
    for name in names {
        count += 1;
        if !safe_path(name) {
            return Err(format!("invalid file name: {name}"));
        }
        for dir in parents(name) {
            let old = *seen.entry(key(dir)).or_insert((dir, true));
            if old != (dir, true) {
                return Err(format!("{dir} clashes with {}", old.0));
            }
        }
        if let Some((old, _)) = seen.insert(key(name), (name, false)) {
            return Err(format!("{name} clashes with {old}"));
        }
    }
    if count > MAX_FILES + 2 {
        return Err(format!("more than {MAX_FILES} files"));
    }
    Ok(())
}

/// Everything below `dir` as `/` paths. Folders end with `/`; links are listed but not followed.
pub fn list(dir: &Path) -> io::Result<Vec<String>> {
    fn walk(dir: &Path, prefix: &str, out: &mut Vec<String>) -> io::Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|n| io::Error::new(io::ErrorKind::InvalidData, format!("unreadable file name {n:?}")))?;
            let path = format!("{prefix}{name}");
            if entry.file_type()?.is_dir() {
                let path = format!("{path}/");
                walk(&entry.path(), &path, out)?;
                out.push(path);
            } else {
                out.push(path);
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(dir, "", &mut out)?;
    out.sort();
    Ok(out)
}

/// The listing [`list`] gives for a folder that holds exactly `names`.
pub fn expected_list<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut all = std::collections::BTreeSet::new();
    for name in names {
        all.extend(parents(name).map(|d| format!("{d}/")));
        all.insert(name.to_owned());
    }
    all.into_iter().collect()
}

#[test]
fn paths_stay_inside_the_package() {
    for ok in ["app.exe", "libstdc++-6.dll", "models/voice.onnx", "a/b/c/d.txt", "README"] {
        assert!(safe_path(ok), "{ok}");
    }
    for bad in [
        "", "/a", "a/", "a//b", "../a", "a/../b", "a/./b", ".hidden", "a/.unpm-transaction", "a\\b", "C:/a", "a:b",
        "a.", "a./b", "a b", "NUL", "nul.txt", "models/COM1.bin", "a\0", "\u{65e5}",
    ] {
        assert!(!safe_path(bad), "{bad}");
    }
    assert!(!safe_path(&"a/".repeat(100)[..]));
    assert!(!safe_path(&format!("{}/{}", "a".repeat(100), "b".repeat(100))));
    assert_eq!(parents("a/b/c").collect::<Vec<_>>(), ["a", "a/b"]);
    assert_eq!(parents("c").count(), 0);
}

#[test]
fn names_never_clash() {
    assert!(check_names(["a/x", "a/y", "b"], true).is_ok());
    for bad in [["a", "a"], ["a", "a/b"], ["a/b", "a"], ["A/x", "a/y"], ["a/X", "a/x"], ["A", "a/x"]] {
        assert!(check_names(bad, true).is_err(), "{bad:?}");
    }
    assert!(check_names(["README", "readme"], false).is_ok());
    assert!(check_names(["a", "a/b"], false).is_err());
    let many: Vec<_> = (0..MAX_FILES + 3).map(|i| i.to_string()).collect();
    assert!(check_names(many.iter().map(String::as_str), true).is_err());
}
