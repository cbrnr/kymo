//! Saving a file: the one saved before is replaced whole or not at all.

use std::io::{Error, Write};

use kymo::save::write_file;
use kymo_testgen::TempDir;

#[test]
fn a_file_is_created_and_replaced() {
    let dir = TempDir::new();
    let path = dir.path().join("events.tsv");
    for text in ["a longer first text", "second"] {
        write_file(&path, |out| out.write_all(text.as_bytes())).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        assert_eq!(dir.files(), ["events.tsv"]);
    }
}

#[test]
fn a_failed_save_leaves_the_file_as_it_was() {
    let dir = TempDir::new();
    let path = dir.path().join("events.tsv");
    let fail = || {
        write_file(&path, |out| {
            // More than the buffer holds, so some of it is written.
            out.write_all(&[b'x'; 100_000])?;
            Err(Error::other("disk on fire"))
        })
    };
    assert!(fail().is_err());
    assert_eq!(dir.files(), Vec::<String>::new());
    std::fs::write(&path, "precious").unwrap();
    assert_eq!(fail().unwrap_err().to_string(), "disk on fire");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "precious");
    assert_eq!(dir.files(), ["events.tsv"]);
}

#[test]
fn a_write_protected_file_is_not_replaced() {
    let dir = TempDir::new();
    let path = dir.path().join("events.tsv");
    std::fs::write(&path, "precious").unwrap();
    let writable = std::fs::metadata(&path).unwrap().permissions();
    let mut protected = writable.clone();
    protected.set_readonly(true);
    std::fs::set_permissions(&path, protected).unwrap();
    assert!(write_file(&path, |out| out.write_all(b"new")).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "precious");
    assert_eq!(dir.files(), ["events.tsv"]);
    // Windows doesn't delete write-protected files, which the directory's cleanup needs.
    std::fs::set_permissions(&path, writable).unwrap();
}

#[cfg(unix)]
#[test]
fn links_and_permissions_stay() {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let dir = TempDir::new();
    let (file, link) = (dir.path().join("file.tsv"), dir.path().join("link.tsv"));
    std::fs::write(&file, "old").unwrap();
    std::fs::set_permissions(&file, PermissionsExt::from_mode(0o640)).unwrap();
    symlink(&file, &link).unwrap();
    write_file(&link, |out| out.write_all(b"new")).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "new");
    assert!(link.symlink_metadata().unwrap().is_symlink());
    let mode = std::fs::metadata(&file).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o640);
}

/// A folder that allows no new files: the file is written in place.
#[cfg(unix)]
#[test]
fn a_file_in_a_write_protected_folder_is_saved() {
    use std::os::unix::fs::PermissionsExt;

    let dir = TempDir::new();
    let path = dir.path().join("events.tsv");
    std::fs::write(&path, "a longer old text").unwrap();
    std::fs::set_permissions(dir.path(), PermissionsExt::from_mode(0o555)).unwrap();
    let saved = write_file(&path, |out| out.write_all(b"new"));
    std::fs::set_permissions(dir.path(), PermissionsExt::from_mode(0o755)).unwrap();
    saved.unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
}
