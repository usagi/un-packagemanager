pub use unpm_build::versioning;
use semver::Version;
use serde::Deserialize;

#[derive(Deserialize)]
struct Catalog {
    target: String,
    products: Vec<Product>,
}
#[derive(Deserialize)]
struct Product {
    id: String,
    installed: Version,
    pin: Option<Version>,
    releases: Vec<Release>,
}
#[derive(Deserialize)]
struct Release {
    version: Version,
    target: String,
}

/// Shared release selection for CLI, WASM and the native catalogue.
pub fn select<'a>(
    candidates: impl Iterator<Item = &'a Version>,
    installed: Option<&Version>,
    pin: Option<&Version>,
) -> Option<&'a Version> {
    candidates
        .filter(|v| match pin {
            Some(pin) => pin == *v,
            None => versioning::Channel::Stable.accepts(v,false) && installed.is_none_or(|old| *v >= old),
        })
        .max_by(|a, b| a.cmp_precedence(b))
}

pub fn plan(bytes: &[u8]) -> String {
    let catalog: Catalog = serde_json::from_slice(bytes).unwrap();
    let mut lines = Vec::new();
    for p in catalog.products {
        let candidates = p
            .releases
            .iter()
            .filter(|r| r.target == catalog.target)
            .map(|r| &r.version);
        let best = select(candidates, Some(&p.installed), p.pin.as_ref());
        if let Some(v) = best.filter(|v| **v != p.installed) {
            lines.push(format!("{}:{}->{}", p.id, p.installed, v));
        }
    }
    lines.join(",")
}

// One instance per invocation. Buffers live until the instance is dropped.
#[cfg(target_arch = "wasm32")]
mod web {
    #[unsafe(no_mangle)]
    pub extern "C" fn reserve(n: usize) -> *mut u8 {
        vec![0; n].leak().as_mut_ptr()
    }
    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn run(ptr: *const u8, n: usize) -> u64 {
        let result = super::plan(unsafe { std::slice::from_raw_parts(ptr, n) })
            .into_bytes()
            .leak();
        ((result.len() as u64) << 32) | result.as_ptr() as u64
    }
}
