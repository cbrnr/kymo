//! Source files mapped read-only, reading ahead into the operating system's cache, and disk
//! space for the files Kymo writes through a mapping.

use std::fs::File;
use std::ops::Range;

use memmap2::Mmap;

/// Maps `file` read-only.
#[allow(unsafe_code)]
pub(crate) fn map_read_only(file: &File) -> std::io::Result<Mmap> {
    // SAFETY: the mapping is read-only and kymo never writes to source files. Memory mapping
    // is only unsound if another process modifies or truncates the file while it is mapped;
    // like every viewer that maps its input, we accept that (design: source files are
    // memory-mapped read-only and never modified). All reads go through bounds-checked slices.
    unsafe { Mmap::map(file) }
}

/// Makes the empty `file` `len` bytes long, all zero, with its disk space allocated. Needed
/// before writing through a mapping: in a sparse file, a write that finds the disk full ends
/// the process (SIGBUS) rather than failing. Fails with [`StorageFull`] if there isn't
/// enough space.
///
/// Where the file system can't allocate ahead (some network and FUSE ones), the space is only
/// checked, so another program can still use it up.
///
/// [`StorageFull`]: std::io::ErrorKind::StorageFull
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) fn allocate(file: &File, len: u64) -> std::io::Result<()> {
    use rustix::fs::{FallocateFlags, fallocate, fstatvfs};
    use rustix::io::{Errno, retry_on_intr};

    if len == 0 {
        return Ok(());
    }
    // Checked first: allocating more than there is can fill the disk before it fails. File
    // systems without a size (0 blocks) don't tell.
    if let Ok(disk) = fstatvfs(file)
        && disk.f_blocks > 0
        && disk.f_bavail.saturating_mul(disk.f_frsize) < len
    {
        return Err(std::io::ErrorKind::StorageFull.into());
    }
    let unsupported = [Errno::NOTSUP, Errno::OPNOTSUPP, Errno::NOSYS, Errno::INVAL];
    match retry_on_intr(|| fallocate(file, FallocateFlags::empty(), 0, len)) {
        Err(e) if unsupported.contains(&e) => file.set_len(len),
        result => Ok(result?),
    }
}

/// Makes the empty `file` `len` bytes long, all zero. Windows allocates the disk space with
/// the length, as files aren't sparse unless asked for, and fails if there isn't enough.
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub(crate) fn allocate(file: &File, len: u64) -> std::io::Result<()> {
    file.set_len(len)
}

/// Bytes read per call when prefetching.
const PREFETCH_PIECE: usize = 8 << 20;

/// Reads the byte ranges of `file` (clamped to its first `len` bytes) into the operating
/// system's cache. Plain reads fill the page cache much faster than page faults on a mapping
/// (on macOS about 6 against 2 GB/s, even with madvise). Errors only cost speed, so they
/// end the prefetch quietly.
pub(crate) fn prefetch(file: &File, len: u64, ranges: impl IntoIterator<Item = Range<u64>>) {
    let mut buf = Vec::new();
    for range in ranges {
        let end = range.end.min(len);
        let mut at = range.start;
        if at >= end {
            continue;
        }
        buf.resize(((end - at) as usize).min(PREFETCH_PIECE), 0);
        while at < end {
            let piece = &mut buf[..(end - at).min(PREFETCH_PIECE as u64) as usize];
            match read_at(file, piece, at) {
                Ok(0) | Err(_) => return,
                Ok(read) => at += read as u64,
            }
        }
    }
}

#[cfg(unix)]
fn read_at(file: &File, buf: &mut [u8], offset: u64) -> std::io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(file, buf, offset)
}

#[cfg(windows)]
fn read_at(file: &File, buf: &mut [u8], offset: u64) -> std::io::Result<usize> {
    std::os::windows::fs::FileExt::seek_read(file, buf, offset)
}

#[cfg(not(any(unix, windows)))]
fn read_at(_: &File, _: &mut [u8], _: u64) -> std::io::Result<usize> {
    Ok(0)
}
