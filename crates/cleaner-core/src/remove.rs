//! Filesystem operations for one reviewed target. Every name is relative to a
//! directory descriptor, including the destination of a Trash move.
use crate::location::DIRECTORY;
use crate::{CleanupMode, CleanupResult};
use rustix::fd::OwnedFd;
use rustix::fs::{fstat, openat, statat, unlinkat, AtFlags, Dir, FileType, Mode, Stat};
use rustix::io::Errno;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;

fn kind(stat: &Stat) -> FileType {
    FileType::from_raw_mode(stat.st_mode)
}

fn same_entry(a: &Stat, b: &Stat) -> bool {
    a.st_dev == b.st_dev && a.st_ino == b.st_ino && kind(a) == kind(b)
}

fn verify(parent: &OwnedFd, name: &OsStr, expected: &Stat) -> Result<(), Errno> {
    let current = statat(parent, name, AtFlags::SYMLINK_NOFOLLOW)?;
    if same_entry(&current, expected) {
        Ok(())
    } else {
        Err(Errno::STALE)
    }
}

struct Directory {
    fd: OwnedFd,
    entries: std::vec::IntoIter<OsString>,
}

impl Directory {
    fn open(parent: &OwnedFd, name: &OsStr, expected: &Stat) -> Result<Self, Errno> {
        let fd = openat(parent, name, DIRECTORY, Mode::empty())?;
        if !same_entry(expected, &fstat(&fd)?) {
            return Err(Errno::STALE);
        }
        // Take a list before modifying the directory. Unlinking during
        // readdir can otherwise miss entries as directory offsets change.
        let mut names = Vec::new();
        for entry in Dir::read_from(&fd)? {
            let entry = entry?;
            let name = OsStr::from_bytes(entry.file_name().to_bytes());
            if name != "." && name != ".." {
                names.push(name.to_owned());
            }
        }
        Ok(Self {
            fd,
            entries: names.into_iter(),
        })
    }
}

#[derive(Default)]
struct Progress {
    bytes: u64,
    hard_links: HashMap<(u64, u64), u64>,
    processed: usize,
    skipped: usize,
    reason: String,
    crossed_device: bool,
}

impl Progress {
    fn count(&mut self, stat: &Stat) {
        let bytes = stat.st_blocks as u64 * 512;
        let key = (stat.st_dev as u64, stat.st_ino as u64);
        if kind(stat) != FileType::Directory
            && (stat.st_nlink > 1 || self.hard_links.contains_key(&key))
        {
            self.hard_links.insert(key, bytes);
        } else {
            self.bytes += bytes;
        }
        self.processed += 1;
    }

    fn skip(&mut self, name: &OsStr, error: Errno) {
        self.skipped += 1;
        self.crossed_device |= error == Errno::XDEV;
        if self.reason.is_empty() {
            self.reason = format!("{name:?}: {error}");
            if error == Errno::XDEV {
                self.reason.push_str(" (on another volume)");
            }
        }
    }

    fn outcome(self) -> CleanupResult {
        let processed_bytes = self.bytes + self.hard_links.values().sum::<u64>();
        if self.skipped == 0 {
            CleanupResult::Completed { processed_bytes }
        } else if self.processed == 0 {
            CleanupResult::Failed {
                reason: self.reason,
            }
        } else {
            CleanupResult::Partial {
                processed_bytes,
                skipped: self.skipped,
                reason: self.reason,
            }
        }
    }
}

struct Frame {
    dir: Directory,
    name: OsString,
    stat: Stat,
    skipped_before: usize,
}

// Walk one subtree in postorder. For a Trash move, measure and check the
// volume boundary first. For permanent cleanup, count entries as they succeed.
fn subtree(parent: &OwnedFd, name: &OsStr, root: Stat, delete: bool, progress: &mut Progress) {
    fn finish(
        parent: &OwnedFd,
        name: &OsStr,
        stat: &Stat,
        delete: bool,
        progress: &mut Progress,
    ) -> Result<(), Errno> {
        if delete {
            verify(parent, name, stat)?;
            let flags = if kind(stat) == FileType::Directory {
                AtFlags::REMOVEDIR
            } else {
                AtFlags::empty()
            };
            unlinkat(parent, name, flags)?;
        }
        progress.count(stat);
        Ok(())
    }

    if kind(&root) != FileType::Directory {
        if let Err(err) = finish(parent, name, &root, delete, progress) {
            progress.skip(name, err);
        }
        return;
    }
    let dir = match Directory::open(parent, name, &root) {
        Ok(dir) => dir,
        Err(err) => return progress.skip(name, err),
    };
    let device = root.st_dev;
    let mut stack = vec![Frame {
        dir,
        name: name.to_owned(),
        stat: root,
        skipped_before: progress.skipped,
    }];
    while let Some(frame) = stack.last_mut() {
        let Some(child) = frame.dir.entries.next() else {
            let completed = stack.pop().unwrap();
            // A skipped descendant already explains why this directory stays.
            if completed.skipped_before == progress.skipped {
                let fd = stack.last().map_or(parent, |f| &f.dir.fd);
                if let Err(err) = finish(fd, &completed.name, &completed.stat, delete, progress) {
                    progress.skip(&completed.name, err);
                }
            }
            continue;
        };
        let fd = &frame.dir.fd;
        let result = (|| {
            let stat = statat(fd, &child, AtFlags::SYMLINK_NOFOLLOW)?;
            if stat.st_dev != device {
                return Err(Errno::XDEV);
            }
            if kind(&stat) == FileType::Directory {
                let dir = Directory::open(fd, &child, &stat)?;
                Ok(Some(Frame {
                    dir,
                    name: child.clone(),
                    stat,
                    skipped_before: progress.skipped,
                }))
            } else {
                finish(fd, &child, &stat, delete, progress)?;
                Ok(None)
            }
        })();
        match result {
            Ok(Some(frame)) => stack.push(frame),
            Ok(None) | Err(Errno::NOENT) => {}
            Err(err) => progress.skip(&child, err),
        }
    }
}

#[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
fn move_to_trash(
    parent: &OwnedFd,
    name: &OsStr,
    stat: &Stat,
    trash: &OwnedFd,
) -> Result<(), Errno> {
    use rustix::fs::{renameat_with, RenameFlags};
    let mut destination = name.to_owned();
    let mut short_name = false;
    for suffix in 1u64.. {
        verify(parent, name, stat)?;
        match renameat_with(parent, name, trash, &destination, RenameFlags::NOREPLACE) {
            Err(Errno::NAMETOOLONG) if destination != name && !short_name => {
                short_name = true;
                destination = OsString::from(format!("Recovered item {suffix}"));
            }
            Err(Errno::EXIST) => {
                destination = if short_name {
                    OsString::from("Recovered item")
                } else {
                    name.to_owned()
                };
                destination.push(format!(" {suffix}"));
            }
            result => return result,
        }
    }
    Err(Errno::EXIST)
}

#[cfg(not(any(target_vendor = "apple", target_os = "linux", target_os = "android")))]
fn move_to_trash(_: &OwnedFd, _: &OsStr, _: &Stat, _: &OwnedFd) -> Result<(), Errno> {
    Err(Errno::NOTSUP)
}

fn process(
    fd: &OwnedFd,
    entry: &OsStr,
    stat: Stat,
    expected: &Stat,
    mode: CleanupMode,
    trash: Option<&OwnedFd>,
    progress: &mut Progress,
) {
    if stat.st_dev != expected.st_dev {
        return progress.skip(entry, Errno::XDEV);
    }
    match mode {
        CleanupMode::Permanent => subtree(fd, entry, stat, true, progress),
        CleanupMode::Trash => {
            let mut measured = Progress::default();
            subtree(fd, entry, stat, false, &mut measured);
            if measured.crossed_device {
                return progress.skip(entry, Errno::XDEV);
            }
            match trash
                .ok_or(Errno::NOENT)
                .and_then(|dest| move_to_trash(fd, entry, &stat, dest))
            {
                Ok(()) => {
                    progress.bytes += measured.bytes;
                    progress.hard_links.extend(measured.hard_links);
                    // Rename succeeds as a unit even when some descendants
                    // could not be measured. Bytes are the accessible estimate.
                    progress.processed += 1;
                }
                Err(err) => progress.skip(entry, err),
            }
        }
    }
}

pub(crate) fn apply(
    parent: &OwnedFd,
    name: &OsStr,
    expected: &Stat,
    keep_root: bool,
    mode: CleanupMode,
    trash: Option<&OwnedFd>,
) -> CleanupResult {
    if kind(expected) == FileType::Symlink || verify(parent, name, expected).is_err() {
        return CleanupResult::Refused {
            reason: "The reviewed target changed.".into(),
        };
    }

    if !fstat(parent).is_ok_and(|dir| dir.st_dev == expected.st_dev) {
        return CleanupResult::Refused {
            reason: "The target is on another volume.".into(),
        };
    }
    let mut progress = Progress::default();

    if keep_root {
        let mut directory = match Directory::open(parent, name, expected) {
            Ok(dir) => dir,
            Err(err) => {
                return CleanupResult::Failed {
                    reason: err.to_string(),
                }
            }
        };
        for child in directory.entries.by_ref() {
            match statat(&directory.fd, &child, AtFlags::SYMLINK_NOFOLLOW) {
                Ok(stat) => process(
                    &directory.fd,
                    &child,
                    stat,
                    expected,
                    mode,
                    trash,
                    &mut progress,
                ),
                Err(Errno::NOENT) => {}
                Err(err) => progress.skip(&child, err),
            }
        }
    } else {
        process(
            parent,
            name,
            *expected,
            expected,
            mode,
            trash,
            &mut progress,
        );
    }
    progress.outcome()
}
