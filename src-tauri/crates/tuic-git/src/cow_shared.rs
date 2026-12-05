//! Asks the filesystem whether a path holds data of its own.
//!
//! Worktree warming clones git-ignored directories copy-on-write
//! ([`crate::cow::clone_tree`]). An unmodified clone shares every block with
//! another file, so deleting it frees no data that exists only there. A file
//! written or changed after the clone owns at least one block. Only the
//! filesystem knows which case applies: there is no receipt. When it cannot
//! answer (another filesystem, another platform, any error), the file counts as
//! unique data and is kept.
//!
//! - macOS (APFS): `getattrlist` `ATTR_CMNEXT_PRIVATESIZE` is the byte count no
//!   other file shares; 0 means fully shared. A transparently compressed file
//!   (`UF_COMPRESSED`) keeps its data outside the data fork and also reports 0,
//!   so it counts as unique.
//! - Linux: `FS_IOC_FIEMAP` must flag every extent `FIEMAP_EXTENT_SHARED`.
//!
//! A clone whose source changed later keeps its old blocks to itself: it then
//! reports private bytes and is kept, like a clone changed in place.
//!
//! A file that owns its blocks (a normal copy, or a clone rewritten with the
//! same bytes) is still not unique when the caller names a counterpart, the
//! same path in the main checkout, and that file has the same size and content.
//! The comparison runs only after the filesystem check failed.

use std::fs::Metadata;
use std::path::{Path, PathBuf};

/// What removing a path would lose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnData {
    /// At least one file may hold data that exists nowhere else.
    Unique,
    /// Every file shares all its blocks, or holds no data.
    SharedBlocks,
    /// No file is unique, and at least one owns its blocks but is byte for byte
    /// the file at the same place below the counterpart.
    IdenticalCopy,
}

/// Classify `root` (a file or a directory), stopping at the first file that may
/// hold data no other file has. Symlinks are not followed and hold no file data;
/// empty files and directories hold none either. An unreadable entry counts as
/// unique.
///
/// `counterpart` is the same path in another checkout. It is read only for a
/// file that failed the shared-blocks check: that file is not unique when the
/// counterpart is a regular file of the same size and content.
pub fn own_data(root: &Path, counterpart: Option<&Path>) -> OwnData {
    let mut identical_copy = false;
    let mut pending: Vec<(PathBuf, Option<PathBuf>)> =
        vec![(root.to_path_buf(), counterpart.map(Path::to_path_buf))];
    while let Some((path, counterpart)) = pending.pop() {
        let Ok(metadata) = std::fs::symlink_metadata(&path) else {
            return OwnData::Unique;
        };
        let kind = metadata.file_type();
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            let Ok(entries) = std::fs::read_dir(&path) else {
                return OwnData::Unique;
            };
            for entry in entries {
                let Ok(entry) = entry else {
                    return OwnData::Unique;
                };
                let counterpart = counterpart.as_ref().map(|dir| dir.join(entry.file_name()));
                pending.push((entry.path(), counterpart));
            }
            continue;
        }
        if !kind.is_file() {
            return OwnData::Unique;
        }
        if metadata.len() == 0 || blocks_all_shared(&path, &metadata) {
            continue;
        }
        if !counterpart.is_some_and(|other| same_content(&path, metadata.len(), &other)) {
            return OwnData::Unique;
        }
        identical_copy = true;
    }
    if identical_copy {
        OwnData::IdenticalCopy
    } else {
        OwnData::SharedBlocks
    }
}

/// True when `other` is a regular file (not a link) with the `len` bytes of
/// `file`. The size is compared first, so a file of another size is never read.
/// Any read error counts as different.
fn same_content(file: &Path, len: u64, other: &Path) -> bool {
    use std::io::Read;

    let same_size = std::fs::symlink_metadata(other)
        .is_ok_and(|metadata| metadata.file_type().is_file() && metadata.len() == len);
    if !same_size {
        return false;
    }
    let (Ok(mut left), Ok(mut right)) = (std::fs::File::open(file), std::fs::File::open(other))
    else {
        return false;
    };
    let mut left_chunk = vec![0u8; 64 * 1024];
    let mut right_chunk = vec![0u8; 64 * 1024];
    let mut remaining = len;
    while remaining > 0 {
        let wanted = remaining.min(left_chunk.len() as u64) as usize;
        if left.read_exact(&mut left_chunk[..wanted]).is_err()
            || right.read_exact(&mut right_chunk[..wanted]).is_err()
            || left_chunk[..wanted] != right_chunk[..wanted]
        {
            return false;
        }
        remaining -= wanted as u64;
    }
    // Both files still end here: neither grew while it was read.
    left.read(&mut left_chunk[..1]).is_ok_and(|read| read == 0)
        && right
            .read(&mut right_chunk[..1])
            .is_ok_and(|read| read == 0)
}

#[cfg(target_os = "macos")]
fn blocks_all_shared(file: &Path, metadata: &Metadata) -> bool {
    use std::os::macos::fs::MetadataExt;
    use std::os::unix::ffi::OsStrExt;

    if metadata.st_flags() & libc::UF_COMPRESSED != 0 {
        return false;
    }
    /// `getattrlist` reply: total length, the attributes returned, then the
    /// requested `off_t`.
    #[repr(C)]
    struct Reply {
        length: u32,
        returned: libc::attribute_set_t,
        private_size: libc::off_t,
    }
    const _: () = assert!(std::mem::size_of::<Reply>() == 32);

    let Ok(path) = std::ffi::CString::new(file.as_os_str().as_bytes()) else {
        return false;
    };
    let mut request = libc::attrlist {
        bitmapcount: libc::ATTR_BIT_MAP_COUNT,
        reserved: 0,
        commonattr: libc::ATTR_CMN_RETURNED_ATTRS,
        volattr: 0,
        dirattr: 0,
        fileattr: 0,
        forkattr: libc::ATTR_CMNEXT_PRIVATESIZE,
    };
    let mut reply = Reply {
        length: 0,
        returned: libc::attribute_set_t {
            commonattr: 0,
            volattr: 0,
            dirattr: 0,
            fileattr: 0,
            forkattr: 0,
        },
        private_size: -1,
    };
    // SAFETY: `path` is NUL-terminated, `request` is a valid attrlist and the
    // reply buffer is writable for the size passed.
    let status = unsafe {
        libc::getattrlist(
            path.as_ptr(),
            (&raw mut request).cast(),
            (&raw mut reply).cast(),
            std::mem::size_of::<Reply>(),
            libc::FSOPT_NOFOLLOW | libc::FSOPT_ATTR_CMN_EXTENDED,
        )
    };
    status == 0
        && reply.returned.forkattr & libc::ATTR_CMNEXT_PRIVATESIZE != 0
        && reply.private_size == 0
}

#[cfg(target_os = "linux")]
fn blocks_all_shared(file: &Path, _metadata: &Metadata) -> bool {
    use std::os::fd::AsRawFd;

    // <linux/fiemap.h> and <linux/fs.h>; libc does not export them.
    const FS_IOC_FIEMAP: u32 = 0xC020_660B;
    const FIEMAP_FLAG_SYNC: u32 = 0x1;
    const FIEMAP_EXTENT_LAST: u32 = 0x1;
    const FIEMAP_EXTENT_SHARED: u32 = 0x2000;
    const BATCH: usize = 64;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Extent {
        logical: u64,
        physical: u64,
        length: u64,
        reserved64: [u64; 2],
        flags: u32,
        reserved: [u32; 3],
    }
    #[repr(C)]
    struct Request {
        start: u64,
        length: u64,
        flags: u32,
        mapped: u32,
        count: u32,
        reserved: u32,
        extents: [Extent; BATCH],
    }
    const _: () = assert!(std::mem::size_of::<Extent>() == 56);

    let Ok(handle) = std::fs::File::open(file) else {
        return false;
    };
    let mut start = 0u64;
    loop {
        let mut request = Request {
            start,
            length: u64::MAX - start,
            flags: FIEMAP_FLAG_SYNC,
            mapped: 0,
            count: BATCH as u32,
            reserved: 0,
            extents: [Extent::default(); BATCH],
        };
        // SAFETY: `request` is a `struct fiemap` with room for `count` extents.
        let status = unsafe {
            libc::ioctl(
                handle.as_raw_fd(),
                FS_IOC_FIEMAP as libc::Ioctl,
                &raw mut request,
            )
        };
        if status != 0 {
            return false;
        }
        let mapped = &request.extents[..(request.mapped as usize).min(BATCH)];
        let Some(last) = mapped.last() else {
            // No extent left: the rest of the file is a hole.
            return true;
        };
        for extent in mapped {
            if extent.flags & FIEMAP_EXTENT_SHARED == 0 {
                return false;
            }
            if extent.flags & FIEMAP_EXTENT_LAST != 0 {
                return true;
            }
        }
        let next = last.logical.saturating_add(last.length);
        if next <= start {
            return false;
        }
        start = next;
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn blocks_all_shared(_file: &Path, _metadata: &Metadata) -> bool {
    false
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::fs;

    /// Bytes that span several filesystem blocks and do not compress away.
    pub(crate) fn payload() -> Vec<u8> {
        (0..256 * 1024u32)
            .map(|index| (index.wrapping_mul(2_654_435_761) >> 13) as u8)
            .collect()
    }

    /// Clone the directory `src` into `dest` the way warming does. When the test
    /// filesystem cannot clone, byte-copy its files instead and return false, so
    /// the test asserts the keep fallback.
    pub(crate) fn clone_like_warming(src: &Path, dest: &Path) -> bool {
        if crate::cow::clone_tree(src, dest).is_ok() {
            return true;
        }
        fs::create_dir_all(dest).unwrap();
        for entry in fs::read_dir(src).unwrap() {
            let entry = entry.unwrap();
            fs::write(
                dest.join(entry.file_name()),
                fs::read(entry.path()).unwrap(),
            )
            .unwrap();
        }
        false
    }

    fn scratch() -> tempfile::TempDir {
        tempfile::tempdir().unwrap()
    }

    fn holds_unique_data(root: &Path) -> bool {
        own_data(root, None) == OwnData::Unique
    }

    // Catches: an unmodified clone reported as unique (archives never swept), or a
    // byte copy reported as shared because the check trusts the file name or size.
    #[test]
    fn unmodified_clone_is_shared_and_byte_copy_is_unique() {
        let dir = scratch();
        let source = dir.path().join("source");
        fs::create_dir(&source).unwrap();
        fs::write(source.join("index.bin"), payload()).unwrap();
        fs::write(source.join("empty"), "").unwrap();
        let copy = dir.path().join("copy.bin");
        // Not `fs::copy`: on macOS it clones.
        fs::write(&copy, fs::read(source.join("index.bin")).unwrap()).unwrap();
        let clone = dir.path().join("clone");

        let cloned = clone_like_warming(&source, &clone);

        assert!(holds_unique_data(&copy), "a byte copy owns its blocks");
        assert_eq!(holds_unique_data(&clone), !cloned, "cloned: {cloned}");
    }

    // Catches: a clone changed in place (one block rewritten) still reported as
    // shared, so the sweep deletes the only copy of the change.
    #[test]
    fn clone_changed_in_place_holds_unique_data() {
        let dir = scratch();
        let source = dir.path().join("source");
        fs::create_dir(&source).unwrap();
        fs::write(source.join("index.bin"), payload()).unwrap();
        let clone = dir.path().join("clone");
        clone_like_warming(&source, &clone);
        let changed = clone.join("index.bin");
        let mut bytes = fs::read(&changed).unwrap_or_default();
        bytes[100] ^= 0xff;
        let mut file = fs::OpenOptions::new().write(true).open(&changed).unwrap();
        std::io::Write::write_all(&mut file, &bytes[..4096]).unwrap();
        file.sync_all().unwrap();

        assert!(holds_unique_data(&clone));
    }

    // Catches: the walk ignores a unique file nested below shared ones, follows a
    // symlink out of the tree, or treats a missing path as holding nothing.
    #[test]
    fn walk_finds_nested_unique_file_and_never_follows_links() {
        let dir = scratch();
        let outside = dir.path().join("outside.bin");
        fs::write(&outside, payload()).unwrap();
        let tree = dir.path().join("tree");
        fs::create_dir_all(tree.join("empty/dir")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&outside, tree.join("link")).unwrap();

        assert!(
            !holds_unique_data(&tree),
            "links and empty dirs hold no data"
        );
        fs::write(tree.join("empty/dir/local.db"), payload()).unwrap();
        assert!(holds_unique_data(&tree));
        assert!(holds_unique_data(&dir.path().join("missing")));
    }

    // Catches: a plain copy identical to its counterpart reported as unique, or a
    // file reported as identical because only its size, its name or the target of
    // a link matches.
    #[test]
    fn plain_copy_is_identical_only_to_a_regular_counterpart_with_the_same_bytes() {
        let dir = scratch();
        let (main, archive) = (dir.path().join("main"), dir.path().join("archive"));
        fs::create_dir_all(main.join("nested")).unwrap();
        fs::create_dir_all(archive.join("nested")).unwrap();
        fs::write(main.join("nested/index.bin"), payload()).unwrap();
        fs::write(archive.join("nested/index.bin"), payload()).unwrap();

        assert_eq!(own_data(&archive, Some(&main)), OwnData::IdenticalCopy);
        assert_eq!(own_data(&archive, None), OwnData::Unique);
        assert_eq!(
            own_data(&archive, Some(&dir.path().join("missing"))),
            OwnData::Unique
        );

        let mut last_byte_off = payload();
        *last_byte_off.last_mut().unwrap() ^= 0x01;
        fs::write(archive.join("nested/index.bin"), &last_byte_off).unwrap();
        assert_eq!(own_data(&archive, Some(&main)), OwnData::Unique);

        // A link in the counterpart is not followed, even to identical bytes.
        #[cfg(unix)]
        {
            fs::write(archive.join("nested/index.bin"), payload()).unwrap();
            fs::rename(main.join("nested/index.bin"), main.join("real.bin")).unwrap();
            std::os::unix::fs::symlink(main.join("real.bin"), main.join("nested/index.bin"))
                .unwrap();
            assert_eq!(own_data(&archive, Some(&main)), OwnData::Unique);
        }
    }

    // Catches: the content comparison run before the clone check, so an unmodified
    // clone is reported unique (or read in full) when its counterpart differs.
    #[test]
    fn unmodified_clone_is_shared_whatever_its_counterpart_holds() {
        let dir = scratch();
        let source = dir.path().join("source");
        fs::create_dir(&source).unwrap();
        fs::write(source.join("index.bin"), payload()).unwrap();
        let clone = dir.path().join("clone");
        let cloned = clone_like_warming(&source, &clone);
        let other = dir.path().join("other");
        fs::create_dir(&other).unwrap();
        fs::write(other.join("index.bin"), "different").unwrap();

        let expected = if cloned {
            OwnData::SharedBlocks
        } else {
            OwnData::Unique
        };
        assert_eq!(own_data(&clone, Some(&other)), expected);
    }

    // Catches: a transparently compressed APFS file, whose data lives outside the
    // data fork and so reports zero private bytes, deleted as shared.
    #[cfg(target_os = "macos")]
    #[test]
    fn compressed_file_holds_unique_data() {
        let dir = scratch();
        let plain = dir.path().join("plain.txt");
        fs::write(&plain, "compressible line\n".repeat(20_000)).unwrap();
        let compressed = dir.path().join("compressed.txt");
        let status = std::process::Command::new("ditto")
            .args(["--noclone", "--hfsCompression"])
            .arg(&plain)
            .arg(&compressed)
            .status()
            .unwrap();
        assert!(status.success());

        assert!(holds_unique_data(&compressed));
    }
}
