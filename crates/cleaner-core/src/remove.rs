//! Filesystem operations for one reviewed target. Every name is relative to a
//! directory descriptor, including the destination of a Trash move.
use crate::location::{open_parent, Stamp, DIRECTORY};
use crate::{CleanupMode, CleanupResult};
use rustix::fd::OwnedFd;
use rustix::fs::{
    fstat, mkdirat, openat, statat, unlinkat, AtFlags, Dir, FileType, Mode, OFlags, Stat,
};
use rustix::io::Errno;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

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

// Never unlink a name in the source tree. Capture it atomically in the
// cleaner's private namespace, then check which object the rename captured.
struct Staging {
    fd: OwnedFd,
    path: PathBuf,
}

fn move_exclusive(from: &OwnedFd, name: &OsStr, to: &OwnedFd, dest: &OsStr) -> Result<(), Errno> {
    #[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
    {
        rustix::fs::renameat_with(from, name, to, dest, rustix::fs::RenameFlags::NOREPLACE)
    }
    #[cfg(not(any(target_vendor = "apple", target_os = "linux", target_os = "android")))]
    {
        let _ = (from, name, to, dest);
        Err(Errno::NOTSUP)
    }
}

// Hold the inode through capture so that an unlink and immediate inode reuse
// cannot make a replacement regular file compare equal to the reviewed one.
fn pin_file(parent: &OwnedFd, name: &OsStr, expected: &Stat) -> Result<OwnedFd, Errno> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let access = OFlags::PATH;
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    let access = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY;
    let fd = openat(
        parent,
        name,
        access | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    if Stamp::from(&fstat(&fd)?) != Stamp::from(expected) {
        return Err(Errno::STALE);
    }
    Ok(fd)
}

impl Staging {
    fn open(log_dir: &Path) -> Result<Self, Errno> {
        // The session excludes its log directory from every cleanup selection.
        let name = "Pending cleanup";
        let path = log_dir.join(name);
        let (parent, _) = open_parent(&path)?;
        match mkdirat(&parent, name, Mode::RWXU) {
            Ok(()) | Err(Errno::EXIST) => {}
            Err(error) => return Err(error),
        }
        let fd = openat(&parent, name, DIRECTORY, Mode::empty())?;
        let stat = fstat(&fd)?;
        if stat.st_uid != rustix::process::geteuid().as_raw() || stat.st_mode & 0o077 != 0 {
            return Err(Errno::ACCESS);
        }
        Ok(Self { fd, path })
    }

    fn capture(&self, parent: &OwnedFd, name: &OsStr) -> Result<OsString, Errno> {
        let slot = OsString::from(format!(
            "item-{:016x}",
            getrandom::u64().map_err(|_| Errno::IO)?
        ));
        move_exclusive(parent, name, &self.fd, &slot)?;
        Ok(slot)
    }

    fn finish(
        &self,
        parent: &OwnedFd,
        name: &OsStr,
        slot: &OsStr,
        stat: &Stat,
        progress: &mut Progress,
    ) -> Result<(), Errno> {
        let flags = if kind(stat) == FileType::Directory {
            AtFlags::REMOVEDIR
        } else {
            AtFlags::empty()
        };
        let result = verify(&self.fd, slot, stat).and_then(|()| unlinkat(&self.fd, slot, flags));
        if result.is_err() {
            // A writer may already have recreated the source. Preserve both
            // entries in that case and report where the captured one remains.
            if let Err(error) = move_exclusive(&self.fd, slot, parent, name) {
                progress.reason.push_str(&format!(
                    " Could not restore {name:?} ({error}). Recover the captured entry at {:?}.",
                    self.path.join(slot)
                ));
            }
        }
        result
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
fn subtree(
    parent: &OwnedFd,
    name: &OsStr,
    root: Stat,
    staging: Option<&Staging>,
    progress: &mut Progress,
) {
    fn finish(
        parent: &OwnedFd,
        name: &OsStr,
        stat: &Stat,
        staging: Option<&Staging>,
        progress: &mut Progress,
    ) -> Result<(), Errno> {
        if let Some(staging) = staging {
            let _pin = if kind(stat) == FileType::RegularFile {
                Some(pin_file(parent, name, stat)?)
            } else {
                None
            };
            let slot = staging.capture(parent, name)?;
            staging.finish(parent, name, &slot, stat, progress)?;
        }
        progress.count(stat);
        Ok(())
    }

    if kind(&root) != FileType::Directory {
        if let Err(err) = finish(parent, name, &root, staging, progress) {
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
                if let Err(err) = finish(fd, &completed.name, &completed.stat, staging, progress) {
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
                finish(fd, &child, &stat, staging, progress)?;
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

fn move_to_trash(
    parent: &OwnedFd,
    name: &OsStr,
    stat: &Stat,
    trash: &OwnedFd,
) -> Result<(), Errno> {
    let mut destination = name.to_owned();
    let mut short_name = false;
    for suffix in 1u64.. {
        verify(parent, name, stat)?;
        match move_exclusive(parent, name, trash, &destination) {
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

enum Action<'a> {
    Trash(&'a OwnedFd),
    Permanent(Staging),
}

fn process(
    fd: &OwnedFd,
    entry: &OsStr,
    stat: Stat,
    expected: &Stat,
    action: &Action,
    progress: &mut Progress,
) {
    if stat.st_dev != expected.st_dev {
        return progress.skip(entry, Errno::XDEV);
    }
    match action {
        Action::Permanent(staging) => subtree(fd, entry, stat, Some(staging), progress),
        Action::Trash(trash) => {
            let mut measured = Progress::default();
            subtree(fd, entry, stat, None, &mut measured);
            if measured.crossed_device {
                return progress.skip(entry, Errno::XDEV);
            }
            match move_to_trash(fd, entry, &stat, trash) {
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
    log_dir: &Path,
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
    let action = match mode {
        CleanupMode::Trash => trash.map(Action::Trash).ok_or(Errno::NOENT),
        CleanupMode::Permanent => Staging::open(log_dir).map(Action::Permanent),
    };
    let action = match action {
        Ok(action) => action,
        Err(error) => {
            return CleanupResult::Failed {
                reason: error.to_string(),
            }
        }
    };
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
                    &action,
                    &mut progress,
                ),
                Err(Errno::NOENT) => {}
                Err(err) => progress.skip(&child, err),
            }
        }
    } else {
        process(parent, name, *expected, expected, &action, &mut progress);
    }
    progress.outcome()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn permanent_cleanup_preserves_a_replacement_on_either_side_of_capture() {
        for replace_before_capture in [true, false] {
            let fixture = tempfile::tempdir().unwrap();
            let root = fixture.path().canonicalize().unwrap();
            let selected = root.join("selected");
            let name = selected.file_name().unwrap();
            let (parent, _) = open_parent(&selected).unwrap();
            let staging = Staging::open(&root).unwrap();
            fs::write(&selected, b"reviewed").unwrap();
            let expected = statat(&parent, name, AtFlags::SYMLINK_NOFOLLOW).unwrap();
            let _pin = pin_file(&parent, name, &expected).unwrap();

            if replace_before_capture {
                fs::rename(&selected, root.join("original")).unwrap();
                fs::write(&selected, b"replacement").unwrap();
            }
            let slot = staging.capture(&parent, name).unwrap();
            if !replace_before_capture {
                fs::write(&selected, b"replacement").unwrap();
            }

            let result = staging.finish(&parent, name, &slot, &expected, &mut Progress::default());
            if replace_before_capture {
                assert_eq!(result, Err(Errno::STALE));
                assert_eq!(fs::read(root.join("original")).unwrap(), b"reviewed");
            } else {
                result.unwrap();
            }
            assert_eq!(fs::read(&selected).unwrap(), b"replacement");
            assert_eq!(fs::read_dir(&staging.path).unwrap().count(), 0);
        }
    }

    #[test]
    fn failed_restore_preserves_both_files_and_reports_the_recovery_path() {
        let fixture = tempfile::tempdir().unwrap();
        let root = fixture.path().canonicalize().unwrap();
        let selected = root.join("selected");
        let name = selected.file_name().unwrap();
        let (parent, _) = open_parent(&selected).unwrap();
        let staging = Staging::open(&root).unwrap();
        fs::write(&selected, b"reviewed").unwrap();
        let expected = statat(&parent, name, AtFlags::SYMLINK_NOFOLLOW).unwrap();
        fs::rename(&selected, root.join("original")).unwrap();
        fs::write(&selected, b"first replacement").unwrap();
        let slot = staging.capture(&parent, name).unwrap();
        fs::write(&selected, b"second replacement").unwrap();

        let mut progress = Progress::default();
        let err = staging
            .finish(&parent, name, &slot, &expected, &mut progress)
            .unwrap_err();
        progress.skip(name, err);
        let recovery = staging.path.join(slot);
        assert!(
            matches!(progress.outcome(), CleanupResult::Failed { reason } if reason.contains(recovery.to_str().unwrap()))
        );
        assert_eq!(fs::read(recovery).unwrap(), b"first replacement");
        assert_eq!(fs::read(selected).unwrap(), b"second replacement");
    }
}
