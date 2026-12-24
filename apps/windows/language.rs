//! Shared display preference. Do not localize wire data or command names.
use std::{
    fs, io,
    path::PathBuf,
    sync::{
        LazyLock,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
};
#[cfg(not(windows))]
use std::env;
#[cfg(windows)]
fn system_ja() -> bool {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetUserDefaultUILanguage() -> u16;
    }
    // SAFETY: no arguments, handles or memory passed.
    unsafe { GetUserDefaultUILanguage() & 0x3ff == 0x11 }
}
#[cfg(not(windows))]
fn system_ja() -> bool {
    locale_ja(
        ["LC_ALL", "LC_MESSAGES", "LANG"]
            .into_iter()
            .filter_map(|k| env::var(k).ok()),
    )
}
#[cfg(any(test, not(windows)))]
fn locale_ja(mut values: impl Iterator<Item = impl AsRef<str>>) -> bool {
    values.find(|v| !v.as_ref().is_empty()).is_some_and(|v| {
        v.as_ref()
            .split(['-', '_', '.', '@'])
            .next()
            .unwrap_or("")
            .eq_ignore_ascii_case("ja")
    })
}
fn file() -> io::Result<PathBuf> {
    let paths = unpm_engine::paths::UserPaths::from_env()
        .map_err(|e| io::Error::other(e.to_string()))?;
    Ok(paths.config_dir.join("language"))
}
fn legacy_file() -> Option<PathBuf> {
    unpm_engine::paths::UserPaths::from_env()
        .ok()
        .and_then(|p| p.legacy_config_dir.map(|d| d.join("language")))
}
use unuit_ui::i18n::Catalog;
include!("messages.rs");

fn embedded() -> Catalog<Msg> {
    let mut c = Catalog::new(
        "en-US",
        ITEMS.iter().map(|&(id, path, en, _)| (id, path, en)),
    )
    .expect("invalid embedded English dictionary");
    c.merge("ja-JP", ITEMS.iter().map(|&(_, path, _, ja)| (path, ja)))
        .expect("invalid embedded Japanese dictionary");
    c
}
struct Dictionaries {
    catalog: Catalog<Msg>,
    errors: Vec<(Msg, String)>,
}
fn load(dir: &std::path::Path) -> Dictionaries {
    let mut catalog = embedded();
    let errors = match catalog.load_dir(dir) {
        Ok(r) => r
            .rejected
            .into_iter()
            .map(|(p, e)| (Msg::LanguageReject, format!("{}: {e}", p.display())))
            .collect(),
        Err(e) => {
            catalog = embedded();
            vec![(Msg::LanguageRead, e.to_string())]
        }
    };
    // Short tags are reserved for the original on-disk preference.
    let mut errors = errors;
    for tag in catalog
        .locales()
        .filter(|tag| tag.eq_ignore_ascii_case("ja") || tag.eq_ignore_ascii_case("en"))
    {
        errors.push((
            Msg::LanguageReject,
            format!("{tag}.toml: use ja-JP.toml / en-US.toml"),
        ));
    }
    Dictionaries { catalog, errors }
}
static DATA: LazyLock<Dictionaries> = LazyLock::new(|| match file() {
    Ok(f) => {
        let primary = f.with_file_name("languages");
        if primary.exists() {
            load(&primary)
        } else if let Some(old) = legacy_file().map(|p| p.with_file_name("languages")).filter(|p| p.exists()) {
            load(&old)
        } else {
            load(&primary)
        }
    }
    Err(e) => Dictionaries {
        catalog: embedded(),
        errors: vec![(Msg::LanguageRead, e.to_string())],
    },
});
struct Choice {
    code: &'static str,
    locale: &'static str,
}
const SYSTEM: usize = 0;
const JA: usize = 1;
const EN: usize = 2;
static PREF: AtomicUsize = AtomicUsize::new(SYSTEM);
static HAS_JA: AtomicBool = AtomicBool::new(true);
static CHOICES: LazyLock<Vec<Choice>> = LazyLock::new(|| {
    let catalog = &DATA.catalog;
    let auto = catalog
        .resolve(
            "system",
            if system_ja() { "ja-JP" } else { "en-US" },
            |_| true,
        )
        .unwrap_or("en-US");
    let mut choices = vec![
        Choice {
            code: "system",
            locale: auto,
        },
        Choice {
            code: "ja",
            locale: "ja-JP",
        },
        Choice {
            code: "en",
            locale: "en-US",
        },
    ];
    for tag in catalog.locales() {
        if !["ja", "en", "ja-JP", "en-US"]
            .iter()
            .any(|s| s.eq_ignore_ascii_case(tag))
        {
            choices.push(Choice {
                code: tag,
                locale: tag,
            })
        }
    }
    choices
});
pub fn init() {
    let value = file()
        .ok()
        .and_then(|f| {
            let legacy = legacy_file();
            unpm_engine::paths::read_with_legacy_fallback(&f, legacy.as_deref())
                .ok()
                .flatten()
        })
        .and_then(|b| String::from_utf8(b).ok())
        .unwrap_or_default();
    PREF.store(
        CHOICES
            .iter()
            .position(|c| c.code.eq_ignore_ascii_case(value.trim()))
            .unwrap_or(SYSTEM),
        Relaxed,
    );
    if !DATA.errors.is_empty() {
        eprintln!("{}", diagnostic());
    }
}
pub fn diagnostic() -> String {
    DATA.errors
        .iter()
        .map(|(k, e)| format!("{} {e}", msg(*k)))
        .collect::<Vec<_>>()
        .join(" / ")
}
fn is_ja(tag: &str) -> bool {
    tag.split('-')
        .next()
        .is_some_and(|v| v.eq_ignore_ascii_case("ja"))
}
fn locale() -> &'static str {
    let choice = &CHOICES[PREF.load(Relaxed)];
    if !HAS_JA.load(Relaxed) && is_ja(choice.locale) {
        "en-US"
    } else {
        choice.locale
    }
}
pub fn msg(key: Msg) -> &'static str {
    DATA.catalog.text(locale(), key).expect("embedded key")
}
pub fn format(key: Msg, args: &[(&str, &str)]) -> String {
    DATA.catalog
        .format(locale(), key, args)
        .unwrap_or_else(|e| format!("Translation error ({key:?}): {e}"))
}
pub fn set_fonts(available: bool) {
    HAS_JA.store(available, Relaxed)
}
pub fn japanese() -> bool {
    is_ja(locale())
}
pub fn label() -> &'static str {
    match PREF.load(Relaxed) {
        SYSTEM => {
            if is_ja(locale()) {
                "System · JA"
            } else {
                "System · EN"
            }
        }
        JA => {
            if is_ja(locale()) {
                "日本語"
            } else {
                "JA unavailable"
            }
        }
        EN => "English",
        i => CHOICES[i].code,
    }
}
fn next_pref(current: usize, ja_available: bool, choices: &[Choice]) -> usize {
    (current + 1..choices.len())
        .find(|&i| ja_available || !is_ja(choices[i].locale))
        .unwrap_or(SYSTEM)
}
pub fn cycle() -> io::Result<()> {
    use io::Write;
    let next = next_pref(PREF.load(Relaxed), HAS_JA.load(Relaxed), &CHOICES);
    let path = file()?;
    let dir = path.parent().unwrap();
    fs::create_dir_all(dir)?;
    let mut f = tempfile::NamedTempFile::new_in(dir)?;
    writeln!(f, "{}", CHOICES[next].code)?;
    f.as_file().sync_all()?;
    f.persist(path)?;
    PREF.store(next, Relaxed);
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn coverage() {
        let c = embedded();
        for tag in ["en-US", "ja-JP"] {
            assert_eq!(c.missing_keys(tag).count(), 0);
        }
        for &(k, _, en, ja) in ITEMS {
            assert_eq!(c.text("ja-JP", k), Some(ja));
            assert_eq!(c.text("en-US", k), Some(en));
        }
    }
    #[test]
    fn overlays() {
        let d = tempfile::tempdir().unwrap();
        fs::write(
            d.path().join("fr-FR.toml"),
            "nav.library='Mes applis'\nlibrary.count='Dossiers %{n}'",
        )
        .unwrap();
        fs::write(
            d.path().join("ja-JP.toml"),
            "nav.library='bad'\nlibrary.count='%{wrong}'",
        )
        .unwrap();
        let data = load(d.path());
        assert_eq!(data.errors.len(), 1);
        let c = data.catalog;
        assert_eq!(c.missing_keys("fr-FR").count(), ITEMS.len() - 2);
        assert_eq!(
            c.format("fr-FR", Msg::LibraryCount, &[("n", "7")]).unwrap(),
            "Dossiers 7"
        );
        assert_eq!(c.text("ja-JP", Msg::NavLibrary), Some("ライブラリ"));
        assert_eq!(c.text("fr-FR", Msg::PlanTitle), Some("Review update"));
        let failed = load(&d.path().join("fr-FR.toml"));
        assert!(!failed.errors.is_empty());
        assert_eq!(
            failed.catalog.text("en-US", Msg::NavLibrary),
            Some("Library")
        );
    }
    #[test]
    fn preference_order() {
        let c = &CHOICES[..3];
        assert_eq!(
            [SYSTEM, JA, EN].map(|i| next_pref(i, true, c)),
            [JA, EN, SYSTEM]
        );
        assert_eq!(
            [SYSTEM, JA, EN].map(|i| next_pref(i, false, c)),
            [EN, EN, SYSTEM]
        );
    }
    #[test]
    fn locale_priority() {
        assert!(locale_ja(["", "ja_JP.UTF-8", "en_US"].into_iter()));
        assert!(locale_ja(["ja-JP"].into_iter()));
        for lang in ["C", "POSIX", "fr_FR", "jargon", "en_US.UTF-8"] {
            assert!(!locale_ja([lang, "ja"].into_iter()));
        }
    }
}
