//! Asset/root directory resolution shared by games and tools.
//!
//! Games usually accept an environment override (for packaging or tests) and otherwise probe a few candidate
//! directories next to the working directory or executable. These helpers keep that order in one place.

use std::path::{Path, PathBuf};

/// Return the first existing directory: `env_var` if it is set to an existing directory, otherwise the first
/// existing directory among `candidates`. Non-existing paths and non-directories are skipped.
pub fn resolve_dir(env_var: &str, candidates: &[&Path]) -> Option<PathBuf> {
    if !env_var.is_empty() {
        if let Some(value) = std::env::var_os(env_var) {
            let path = PathBuf::from(value);
            if path.is_dir() {
                return Some(path);
            }
        }
    }
    candidates.iter().find(|p| p.is_dir()).map(|p| p.to_path_buf())
}

/// Resolve `rel` relative to the directory containing the running executable.
///
/// Returns `None` only when the executable path is unavailable or has no parent. Existence is not checked so callers
/// can decide whether a missing directory should fall back or create files there.
pub fn exe_relative(rel: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    Some(dir.join(rel))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("nocturne-platform-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn resolve_dir_honours_env_override_first() {
        let env_dir = temp_dir("env");
        let fallback = temp_dir("fallback");
        let var = format!("NOCTURNE_PLATFORM_TEST_ENV_{}", std::process::id());
        std::env::set_var(&var, &env_dir);
        let got = resolve_dir(&var, &[fallback.as_path()]);
        std::env::remove_var(&var);
        assert_eq!(got.as_deref(), Some(env_dir.as_path()));
        let _ = std::fs::remove_dir_all(&env_dir);
        let _ = std::fs::remove_dir_all(&fallback);
    }

    #[test]
    fn resolve_dir_falls_through_env_and_candidates_in_order() {
        let var = format!("NOCTURNE_PLATFORM_TEST_MISSING_{}", std::process::id());
        std::env::remove_var(&var);
        let missing = temp_dir("missing").join("does-not-exist");
        let first = temp_dir("order-first");
        let second = temp_dir("order-second");
        let got = resolve_dir(&var, &[missing.as_path(), first.as_path(), second.as_path()]);
        assert_eq!(got.as_deref(), Some(first.as_path()));

        // An env var pointing at a file (not a directory) must also fall through to the candidates.
        let file = first.join("file.txt");
        std::fs::write(&file, b"x").unwrap();
        std::env::set_var(&var, &file);
        let got = resolve_dir(&var, &[first.as_path(), second.as_path()]);
        std::env::remove_var(&var);
        assert_eq!(got.as_deref(), Some(first.as_path()));

        assert_eq!(resolve_dir(&var, &[missing.as_path()]), None);

        let _ = std::fs::remove_dir_all(&first);
        let _ = std::fs::remove_dir_all(&second);
    }

    #[test]
    fn exe_relative_joins_the_executable_directory() {
        let exe = std::env::current_exe().unwrap();
        let expected = exe.parent().unwrap().join("assets");
        assert_eq!(exe_relative("assets"), Some(expected));
    }
}
