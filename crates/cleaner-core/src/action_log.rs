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
