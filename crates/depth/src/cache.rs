//! On-disk depth map cache: one 16-bit PNG per wallpaper + model.

use crate::{model::MODEL_ID, DepthError, DepthMap};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Cache file for `wallpaper` in `dir`. Changes whenever the file's path, size or
/// modification time change, or the model does.
// shortcut: keyed on file metadata, not contents; an edit that keeps size and mtime
// would reuse a stale map. Hash the file if that ever matters.
pub fn cache_path(dir: &Path, wallpaper: &Path) -> Result<PathBuf, DepthError> {
    let meta = std::fs::metadata(wallpaper)?;
    let mtime = meta
        .modified()?
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let canonical = std::fs::canonicalize(wallpaper)?;
    Ok(dir.join(format!(
        "{}.png",
        key(&canonical.to_string_lossy(), meta.len(), mtime)
    )))
}

fn key(path: &str, len: u64, mtime_ns: u128) -> String {
    let digest = Sha256::digest(format!("{MODEL_ID}\n{path}\n{len}\n{mtime_ns}"));
    crate::model::hex(&digest[..16])
}

/// Cached depth map, or `None` if absent or unreadable (it'll be regenerated).
pub fn load(path: &Path) -> Option<DepthMap> {
    if !path.exists() {
        return None;
    }
    match DepthMap::load_png(path) {
        Ok(map) => Some(map),
        Err(e) => {
            tracing::warn!(?path, "ignoring unreadable depth cache: {e}");
            None
        }
    }
}

pub fn store(path: &Path, map: &DepthMap) -> Result<(), DepthError> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    map.save_png(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_changes_with_any_input() {
        let base = key("/a.png", 10, 1);
        assert_eq!(base, key("/a.png", 10, 1));
        assert_ne!(base, key("/b.png", 10, 1));
        assert_ne!(base, key("/a.png", 11, 1));
        assert_ne!(base, key("/a.png", 10, 2));
        assert_eq!(base.len(), 32);
    }

    #[test]
    fn store_then_load_via_cache_path() {
        let dir = std::env::temp_dir().join(format!("lyricwall-depthcache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let wallpaper = dir.join("w.png");
        std::fs::write(&wallpaper, b"not really a png").unwrap();
        let path = cache_path(&dir.join("cache"), &wallpaper).unwrap();
        assert!(load(&path).is_none());
        let map = DepthMap {
            width: 2,
            height: 1,
            data: vec![0, 65535],
        };
        store(&path, &map).unwrap();
        assert_eq!(load(&path), Some(map));

        // Touching the wallpaper (new size here) gives a different cache file.
        std::fs::write(&wallpaper, b"changed contents!!").unwrap();
        assert_ne!(cache_path(&dir.join("cache"), &wallpaper).unwrap(), path);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn unreadable_cache_is_ignored() {
        let dir = std::env::temp_dir().join(format!("lyricwall-depthbad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bad = dir.join("bad.png");
        std::fs::write(&bad, b"garbage").unwrap();
        assert!(load(&bad).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}
