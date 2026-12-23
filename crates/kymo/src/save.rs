//! Saving files without ever losing the one saved before.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

/// Writes the file at `path` with `write`. An existing file is replaced only once the new
/// one is complete and on the disk; on error it stays as it was.
///
/// The new file is written beside it and renamed. Where that isn't possible (the folder
/// doesn't allow new files, or `path` is a device), it is written in place.
pub fn write_file(
    path: &Path,
    write: impl FnOnce(&mut BufWriter<&File>) -> io::Result<()>,
) -> io::Result<()> {
    // Through a link, so the file it points to is replaced and not the link.
    let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let existing = match fs::metadata(&path) {
        Ok(meta) => {
            // A rename would also replace a file that is write-protected.
            OpenOptions::new().write(true).open(&path)?;
            Some(meta)
        }
        Err(_) => None,
    };
    let replaceable = existing.as_ref().is_none_or(fs::Metadata::is_file);
    let Some((file, temporary)) = replaceable.then(|| create_beside(&path)).flatten() else {
        return fill(&File::create(&path)?, write);
    };
    let written = fill(&file, write).and_then(|()| {
        if let Some(meta) = existing {
            // Some file systems have no permissions to set.
            let _ = file.set_permissions(meta.permissions());
        }
        file.sync_all()
    });
    // Closed first: Windows may refuse to rename an open file.
    drop(file);
    let saved = written.and_then(|()| fs::rename(&temporary, &path));
    if saved.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    saved
}

fn fill(
    file: &File,
    write: impl FnOnce(&mut BufWriter<&File>) -> io::Result<()>,
) -> io::Result<()> {
    let mut out = BufWriter::new(file);
    write(&mut out)?;
    out.flush()
}

/// A new hidden file in the folder of `path`, or `None` if there can't be one.
fn create_beside(path: &Path) -> Option<(File, PathBuf)> {
    let mut name = std::ffi::OsString::from(".");
    name.push(path.file_name()?);
    name.push(format!(".{}.tmp", std::process::id()));
    let temporary = path.with_file_name(name);
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)
        .ok()?;
    Some((file, temporary))
}
