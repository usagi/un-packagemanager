//! Safe Trash-based uninstall options and target boundary validation.
#![forbid(unsafe_code)]

use crate::error::{EngineError, ErrorCode};
use std::path::{Component, Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UninstallOptions {
    pub unregister: bool,
    pub remove_side_effects: bool,
    pub move_to_trash: bool,
}

impl Default for UninstallOptions {
    fn default() -> Self {
        Self {
            unregister: true,
            remove_side_effects: false,
            move_to_trash: false,
        }
    }
}

impl UninstallOptions {
    /// Moving the installation directory to Trash requires removing its library entry.
    pub fn enforce_invariants(&mut self) {
        if self.move_to_trash {
            self.unregister = true;
        }
    }

    pub fn any_selected(&self) -> bool {
        self.unregister || self.remove_side_effects || self.move_to_trash
    }
}

pub struct TrashValidationContext<'a> {
    pub target: &'a Path,
    pub self_exe_dir: Option<&'a Path>,
    pub other_placements: &'a [PathBuf],
    pub forbidden_roots: &'a [PathBuf],
    pub has_managed_marker: bool,
    pub has_active_transaction: bool,
}

fn canonical_or_self(path: &Path) -> PathBuf {
    path.canonicalize().unwrap_or_else(|_| path.to_path_buf())
}

fn component_depth(path: &Path) -> usize {
    path.components()
        .filter(|c| matches!(c, Component::Normal(_)))
        .count()
}

pub fn validate_trash_target(ctx: &TrashValidationContext<'_>) -> Result<(), EngineError> {
    if !ctx.target.is_absolute() {
        return Err(EngineError::new(
            ErrorCode::InvalidPath,
            "trash target must be an absolute path",
        ));
    }
    let meta = ctx.target.symlink_metadata().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            EngineError::new(ErrorCode::NotFound, "trash target does not exist")
        } else {
            EngineError::from(e)
        }
    })?;
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return Err(EngineError::new(
            ErrorCode::InvalidPath,
            "trash target must be a real directory (not a file or symlink)",
        ));
    }
    if !ctx.has_managed_marker {
        return Err(EngineError::new(
            ErrorCode::InvalidPath,
            "refusing to trash a folder without UNPM management metadata",
        ));
    }
    if ctx.has_active_transaction {
        return Err(EngineError::new(
            ErrorCode::AlreadyLocked,
            "refusing to trash while an update transaction is pending",
        ));
    }

    let canon = ctx.target.canonicalize()?;
    if component_depth(&canon) < 2 {
        return Err(EngineError::new(
            ErrorCode::InvalidPath,
            "refusing to trash a drive root or top-level directory",
        ));
    }

    for root in ctx.forbidden_roots {
        let r = canonical_or_self(root);
        if canon == r || r.starts_with(&canon) {
            return Err(EngineError::new(
                ErrorCode::InvalidPath,
                "refusing to trash a protected system or profile root",
            ));
        }
    }

    if let Some(self_dir) = ctx.self_exe_dir {
        let sd = canonical_or_self(self_dir);
        if sd == canon || sd.starts_with(&canon) {
            return Err(EngineError::new(
                ErrorCode::InvalidPath,
                "refusing to trash the directory running UNPM itself",
            ));
        }
    }

    for other in ctx.other_placements {
        let o = canonical_or_self(other);
        if o == canon {
            continue;
        }
        if o.starts_with(&canon) || canon.starts_with(&o) {
            return Err(EngineError::new(
                ErrorCode::InvalidPath,
                "refusing to trash a directory that overlaps another registered placement",
            ));
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn options_defaults_and_invariants() {
        let mut opts = UninstallOptions::default();
        assert!(opts.unregister);
        assert!(!opts.remove_side_effects);
        assert!(!opts.move_to_trash);
        assert!(opts.any_selected());

        opts.unregister = false;
        assert!(!opts.any_selected());

        opts.move_to_trash = true;
        opts.enforce_invariants();
        assert!(opts.unregister);
        assert!(opts.any_selected());
    }

    #[test]
    fn rejects_nested_self_root_missing_marker_and_busy_targets() {
        let tmp = tempfile::tempdir().unwrap();
        let parent = tmp.path().join("Apps").join("Outer");
        let child = parent.join("Inner");
        let self_dir = tmp.path().join("Apps").join("SelfRun");
        let clean = tmp.path().join("Apps").join("CleanApp");
        let protected = tmp.path().join("Protected");
        fs::create_dir_all(&child).unwrap();
        fs::create_dir_all(&self_dir).unwrap();
        fs::create_dir_all(&clean).unwrap();
        fs::create_dir_all(&protected).unwrap();

        let base = TrashValidationContext {
            target: &clean,
            self_exe_dir: Some(&self_dir),
            other_placements: &[],
            forbidden_roots: std::slice::from_ref(&protected),
            has_managed_marker: true,
            has_active_transaction: false,
        };
        assert!(validate_trash_target(&base).is_ok());

        assert!(
            validate_trash_target(&TrashValidationContext {
                has_managed_marker: false,
                ..base
            })
            .is_err()
        );
        assert!(
            validate_trash_target(&TrashValidationContext {
                has_active_transaction: true,
                ..base
            })
            .is_err()
        );
        assert!(
            validate_trash_target(&TrashValidationContext {
                target: &self_dir,
                ..base
            })
            .is_err()
        );
        assert!(
            validate_trash_target(&TrashValidationContext {
                target: &protected,
                ..base
            })
            .is_err()
        );
        // Nested parent containing child placement
        assert!(
            validate_trash_target(&TrashValidationContext {
                target: &parent,
                other_placements: std::slice::from_ref(&child),
                ..base
            })
            .is_err()
        );
        // Nested child inside parent placement
        assert!(
            validate_trash_target(&TrashValidationContext {
                target: &child,
                other_placements: std::slice::from_ref(&parent),
                ..base
            })
            .is_err()
        );
    }
}
