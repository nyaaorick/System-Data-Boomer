//! Append cleanup outcomes to the launching user's action log.
use crate::{Candidate, CleanerContext, CleanupMode, CleanupResult};
use rustix::fs::{fstat, mkdirat, open, openat, statat, AtFlags, FileType, Mode, OFlags, Stat};
use rustix::io::Errno;
use std::fs::File;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::Component;
use std::time::{SystemTime, UNIX_EPOCH};

fn validate_file(stat: &Stat) -> io::Result<()> {
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile || stat.st_nlink != 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "The action log must be a regular file with one link.",
        ));
    }
    Ok(())
}

pub(crate) fn open_log(context: &CleanerContext) -> io::Result<File> {
    let path = &context.log_dir;
    let invalid = || io::Error::new(io::ErrorKind::InvalidInput, "Invalid action log directory.");
    let relative = path.strip_prefix("/").map_err(|_| invalid())?;
    if relative.as_os_str().is_empty()
        || relative
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
    {
        return Err(invalid());
    }

    let directory = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut dir = open("/", directory, Mode::empty())?;
    for name in relative.iter() {
        dir = match openat(&dir, name, directory, Mode::empty()) {
            Err(Errno::NOENT) => {
                match mkdirat(&dir, name, Mode::RWXU) {
                    Ok(()) | Err(Errno::EXIST) => {}
                    Err(err) => return Err(err.into()),
                }
                openat(&dir, name, directory, Mode::empty())?
            }
            other => other?,
        };
    }

    let flags =
        OFlags::WRONLY | OFlags::APPEND | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let fd = match openat(
        &dir,
        "actions.log",
        flags | OFlags::CREATE | OFlags::EXCL,
        Mode::RUSR | Mode::WUSR,
    ) {
        Err(Errno::EXIST) => {
            let expected = statat(&dir, "actions.log", AtFlags::SYMLINK_NOFOLLOW)?;
            validate_file(&expected)?;
            let fd = openat(&dir, "actions.log", flags, Mode::empty())?;
            let actual = fstat(&fd)?;
            validate_file(&actual)?;
            if (expected.st_dev, expected.st_ino) != (actual.st_dev, actual.st_ino) {
                return Err(io::Error::other("The action log changed while opening it."));
            }
            fd
        }
        other => other?,
    };
    Ok(File::from(fd))
}

pub(crate) fn record(
    file: &mut File,
    candidate: &Candidate,
    mode: CleanupMode,
    result: &CleanupResult,
) -> io::Result<()> {
    let verb = match mode {
        CleanupMode::Trash => "TRASH",
        CleanupMode::Permanent => "DELETE",
    };
    let (bytes, detail) = match result {
        CleanupResult::Completed { processed_bytes } => (*processed_bytes, String::new()),
        CleanupResult::Partial {
            processed_bytes,
            skipped,
            ..
        } => (*processed_bytes, format!("\tskipped={skipped}")),
        CleanupResult::Failed { .. } => (0, "\tfailed".to_owned()),
        CleanupResult::Refused { .. } => (0, "\trefused".to_owned()),
    };
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(io::Error::other)?
        .as_secs();
    // A filename can contain tabs, newlines or invalid UTF-8. Keep each record
    // on a single line and preserve the exact path bytes.
    let path = candidate.display_path.as_os_str().as_bytes().escape_ascii();
    let line = format!(
        "{timestamp}\t{verb}\t{}\t{path}\t{bytes}{detail}\n",
        candidate.catalog_id
    );
    file.write_all(line.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::{symlink, PermissionsExt};

    #[test]
    fn creates_private_log_and_preserves_existing_entries() -> io::Result<()> {
        let fixture = tempfile::tempdir()?;
        let home = fixture.path().canonicalize()?;
        let context = CleanerContext::macos(&home);
        open_log(&context)?.write_all(b"first\n")?;
        open_log(&context)?.write_all(b"second\n")?;
        let log = context.log_dir.join("actions.log");
        assert_eq!(fs::read(&log)?, b"first\nsecond\n");
        assert_eq!(fs::metadata(log)?.permissions().mode() & 0o077, 0);
        Ok(())
    }

    #[test]
    fn linked_directories_and_log_files_cannot_redirect_writes() -> io::Result<()> {
        let fixture = tempfile::tempdir()?;
        let base = fixture.path().canonicalize()?;
        let context = CleanerContext::macos(&base.join("home"));
        let outside = base.join("outside");
        fs::create_dir(&context.user_home)?;
        fs::create_dir(&outside)?;
        symlink(&outside, context.user_home.join("Library"))?;
        assert!(open_log(&context).is_err());
        assert_eq!(fs::read_dir(&outside)?.count(), 0);
        fs::remove_file(context.user_home.join("Library"))?;
        fs::create_dir_all(&context.log_dir)?;
        let log = context.log_dir.join("actions.log");
        let sentinel = outside.join("sentinel");
        fs::write(&sentinel, b"keep")?;
        symlink(&sentinel, &log)?;
        assert!(open_log(&context).is_err());
        fs::remove_file(&log)?;
        fs::hard_link(&sentinel, &log)?;
        assert!(open_log(&context).is_err());
        assert_eq!(fs::read(sentinel)?, b"keep");
        Ok(())
    }
}
