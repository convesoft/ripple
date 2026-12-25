//! What a directory holds, to show that a command changed nothing there.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// The directory itself comes first. Its time also shows a file that existed only for a moment.
pub fn listing(directory: &Path) -> Vec<(PathBuf, u64, SystemTime, Option<Vec<u8>>)> {
    let Ok(entries) = fs::read_dir(directory) else {
        return vec![];
    };
    let mut paths: Vec<_> = entries.map(|entry| entry.unwrap().path()).collect();
    paths.push(directory.into());
    paths.sort();
    let entry = |path: PathBuf| {
        let metadata = fs::metadata(&path).unwrap();
        let bytes = fs::read(&path).ok();
        (path, metadata.len(), metadata.modified().unwrap(), bytes)
    };
    paths.into_iter().map(entry).collect()
}
