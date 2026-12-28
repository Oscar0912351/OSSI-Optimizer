//! Folders the engine empties itself (16 §6): only the contents of a fixed
//! root, never the root, never through a junction or symbolic link, and a
//! file in use is skipped.

use std::fs;
use std::io;
use std::os::windows::fs::MetadataExt;
use std::path::Path;

use windows::core::PCWSTR;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::{
    FindClose, FindFirstFileW, FindNextFileW, WIN32_FIND_DATAW,
};

use crate::measure::Cancel;

const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;

/// What emptying a root did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Emptied {
    pub deleted_bytes: u64,
    /// Files that could not be deleted, most often because they are in use.
    pub skipped: u32,
}

fn is_link(meta: &fs::Metadata) -> bool {
    meta.file_type().is_symlink() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

/// The root itself, when it is a real folder; `None` when it does not exist
/// or is a link.
fn real_dir(root: &Path) -> io::Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(root) {
        Ok(meta) if meta.is_dir() && !is_link(&meta) => Ok(Some(meta)),
        Ok(_) => Ok(None),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Bytes in the files below `root`, without following links. `None` when
/// the root does not exist.
pub(crate) fn size(root: &Path) -> io::Result<Option<u64>> {
    if real_dir(root)?.is_none() {
        return Ok(None);
    }
    Ok(Some(size_below(root)))
}

/// A find handle, closed when it leaves scope.
struct Find(HANDLE);

impl Drop for Find {
    fn drop(&mut self) {
        // SAFETY: the handle came from FindFirstFileW and is closed once.
        let _ = unsafe { FindClose(self.0) };
    }
}

/// The files below `dir`, enumerated a folder at a time: one call fills a
/// whole directory listing, instead of one call per file. A shader cache can
/// hold tens of thousands of files, so this is the difference between a walk
/// that costs a second and one that costs a minute on a hard drive.
fn size_below(dir: &Path) -> u64 {
    let pattern = crate::sys::wide(&format!("{}\\*", dir.display()));
    let mut data = WIN32_FIND_DATAW::default();
    // SAFETY: the pattern is null-terminated; the handle is closed by `Find`.
    let Ok(handle) = (unsafe { FindFirstFileW(PCWSTR(pattern.as_ptr()), &mut data) }) else {
        return 0;
    };
    let find = Find(handle);
    let mut total = 0u64;
    loop {
        let name = crate::sys::from_wide(&data.cFileName);
        let attributes = data.dwFileAttributes;
        if name != "."
            && name != ".."
            && attributes & FILE_ATTRIBUTE_REPARSE_POINT == 0
            && !name.is_empty()
        {
            if attributes & FILE_ATTRIBUTE_DIRECTORY != 0 {
                total += size_below(&dir.join(&name));
            } else {
                total += (u64::from(data.nFileSizeHigh) << 32) | u64::from(data.nFileSizeLow);
            }
        }
        // SAFETY: the handle is open and the buffer is the same one.
        if unsafe { FindNextFileW(find.0, &mut data) }.is_err() {
            break;
        }
    }
    total
}

/// Deletes everything below `root` that can be deleted and keeps `root`.
/// Stops between files once `cancel` is cancelled.
pub(crate) fn empty(root: &Path, cancel: &Cancel) -> io::Result<Emptied> {
    let mut done = Emptied::default();
    if cancel.is_cancelled() || real_dir(root)?.is_none() {
        return Ok(done);
    }
    empty_below(root, &mut done, cancel);
    Ok(done)
}

fn empty_below(dir: &Path, done: &mut Emptied, cancel: &Cancel) {
    if cancel.is_cancelled() {
        return;
    }
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => {
            log::warn!("cleanup: {} could not be read: {error}", dir.display());
            done.skipped += 1;
            return;
        }
    };
    for entry in entries.flatten() {
        if cancel.is_cancelled() {
            return;
        }
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            done.skipped += 1;
            continue;
        };
        if is_link(&meta) {
            log::info!("cleanup: {} is a link and is left alone", path.display());
            continue;
        }
        if meta.is_dir() {
            empty_below(&path, done, cancel);
            // Not empty when something below it was in use.
            let _ = fs::remove_dir(&path);
        } else {
            match fs::remove_file(&path) {
                Ok(()) => done.deleted_bytes += meta.len(),
                Err(_) => done.skipped += 1,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ossi-cleanup-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        if let Err(error) = fs::create_dir_all(dir.join("sub").join("deeper")) {
            panic!("scratch folder: {error}");
        }
        dir
    }

    fn write(path: &Path, bytes: usize) {
        if let Err(error) = fs::write(path, vec![7u8; bytes]) {
            panic!("{}: {error}", path.display());
        }
    }

    #[test]
    fn a_missing_root_has_no_size_and_nothing_to_empty() {
        let missing = std::env::temp_dir().join("ossi-cleanup-does-not-exist-31337");
        assert_eq!(size(&missing).ok(), Some(None));
        assert_eq!(
            empty(&missing, &Cancel::new()).ok(),
            Some(Emptied::default())
        );
    }

    #[test]
    fn a_cancelled_empty_leaves_the_files_alone() {
        let root = scratch("cancelled");
        write(&root.join("a.bin"), 10);
        let cancel = Cancel::new();
        cancel.cancel();
        assert_eq!(empty(&root, &cancel).ok(), Some(Emptied::default()));
        assert!(root.join("a.bin").is_file());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_contents_go_and_the_root_stays() {
        let root = scratch("empty");
        write(&root.join("a.bin"), 10);
        write(&root.join("sub").join("b.bin"), 20);
        write(&root.join("sub").join("deeper").join("c.bin"), 30);
        assert_eq!(size(&root).ok(), Some(Some(60)));
        let done = empty(&root, &Cancel::new()).ok();
        assert_eq!(
            done,
            Some(Emptied {
                deleted_bytes: 60,
                skipped: 0
            })
        );
        assert!(root.is_dir());
        assert_eq!(fs::read_dir(&root).map(|e| e.count()).ok(), Some(0));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_file_in_use_is_skipped() {
        let root = scratch("in-use");
        let busy = root.join("busy.bin");
        write(&busy, 5);
        write(&root.join("free.bin"), 7);
        // Opened without sharing delete, as a running driver holds its cache.
        let held = {
            use std::os::windows::fs::OpenOptionsExt;
            // FILE_SHARE_READ only.
            std::fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(&busy)
        };
        assert!(held.is_ok());
        let done = empty(&root, &Cancel::new()).ok();
        assert_eq!(
            done,
            Some(Emptied {
                deleted_bytes: 7,
                skipped: 1
            })
        );
        drop(held);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_root_that_is_a_file_is_not_emptied() {
        let root = scratch("file-root");
        let file = root.join("not-a-folder");
        write(&file, 3);
        assert_eq!(size(&file).ok(), Some(None));
        assert_eq!(empty(&file, &Cancel::new()).ok(), Some(Emptied::default()));
        assert!(file.is_file());
        let _ = fs::remove_dir_all(&root);
    }
}
