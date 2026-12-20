//! Cheap picture of a library folder: names, sizes and times only, no file is opened. Two
//! pictures tell whether anything changed, and in which top-level folder, without a scan.
use super::is_excluded;
use crate::files::is_linked;
use std::{
    collections::{HashMap, HashSet},
    ffi::OsStr,
    fs::Metadata,
    hash::{DefaultHasher, Hash, Hasher},
    io,
    path::Path,
    sync::atomic::{AtomicBool, Ordering},
    time::UNIX_EPOCH,
};

/// Top-level entries of a library (see [`top_level_key`]) a scan is limited to.
pub type Scope = HashSet<u64>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SnapshotEntry {
    signature: u64,
    /// Key of the top-level entry this file belongs to.
    pub top: u64,
}

/// Files by hashed relative path. Hashes keep the memory of a large library to a few MiB.
pub type Snapshot = HashMap<u64, SnapshotEntry>;

fn hash(value: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

pub fn top_level_key(name: &OsStr) -> u64 {
    hash(name)
}

fn signature(metadata: &Metadata) -> u64 {
    let modified = metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok());
    // The change time also moves when permissions are repaired, which makes a file readable
    // without touching its contents.
    #[cfg(unix)]
    let changed = {
        use std::os::unix::fs::MetadataExt;
        (metadata.ctime(), metadata.ctime_nsec())
    };
    #[cfg(not(unix))]
    let changed = ();
    hash((metadata.len(), modified, changed))
}

/// Blocking: run it on a blocking worker. Skips exactly what the scan skips.
pub fn snapshot(
    root: &Path,
    excluded_patterns: &[String],
    cancel: &AtomicBool,
) -> io::Result<Snapshot> {
    let mut files = Snapshot::new();
    let mut pending = vec![(root.to_path_buf(), String::new(), None)];
    while let Some((directory, prefix, top)) = pending.pop() {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::other("snapshot cancelled"));
        }
        let listing = std::fs::read_dir(&directory)
            .and_then(|entries| entries.collect::<io::Result<Vec<_>>>());
        let entries = match (listing, top) {
            (Ok(entries), _) => entries,
            (Err(error), None) => return Err(error),
            // An unreadable folder counts as one entry: repairing its rights is a change.
            (Err(_), Some(top)) => {
                if let Ok(metadata) = std::fs::symlink_metadata(&directory) {
                    let signature = signature(&metadata);
                    files.insert(hash(&prefix), SnapshotEntry { signature, top });
                }
                continue;
            }
        };
        if top.is_some()
            && entries
                .iter()
                .any(|e| super::filter::is_ignore_marker(&e.file_name()))
        {
            continue;
        }
        for entry in entries {
            let name = entry.file_name();
            let text = name.to_string_lossy();
            let relative = format!("{prefix}{text}");
            if is_excluded(&relative, &text, excluded_patterns) {
                continue;
            }
            let Ok(metadata) = std::fs::symlink_metadata(entry.path()) else {
                continue;
            };
            if is_linked(&metadata) {
                continue;
            }
            let top = top.unwrap_or_else(|| top_level_key(&name));
            if metadata.is_dir() {
                pending.push((entry.path(), format!("{relative}/"), Some(top)));
            } else if metadata.is_file() {
                let signature = signature(&metadata);
                files.insert(hash(&relative), SnapshotEntry { signature, top });
            }
        }
    }
    Ok(files)
}
