//! Open each component of an absolute path without following links.
use rustix::fd::OwnedFd;
use rustix::fs::{fstat, open, openat, FileType, Mode, OFlags, Stat};
use rustix::io::Errno;
use std::path::{Component, Path};

pub(crate) const DIRECTORY: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Object(u64, u64, FileType);

impl From<&Stat> for Object {
    fn from(s: &Stat) -> Self {
        Self(
            s.st_dev as u64,
            s.st_ino as u64,
            FileType::from_raw_mode(s.st_mode),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Stamp {
    pub object: Object,
    change_time: (i64, i64),
}

impl From<&Stat> for Stamp {
    fn from(s: &Stat) -> Self {
        Self {
            object: s.into(),
            change_time: (s.st_ctime as i64, s.st_ctime_nsec as i64),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Identity {
    pub parents: Vec<Object>,
    pub entry: Stamp,
}

pub(crate) fn open_parent(path: &Path) -> Result<(OwnedFd, Vec<Object>), Errno> {
    if !path.is_absolute() || path.components().any(|c| c == Component::ParentDir) {
        return Err(Errno::INVAL);
    }
    let parent = path.parent().ok_or(Errno::INVAL)?;
    let mut dir = open("/", DIRECTORY, Mode::empty())?;
    let mut parents = vec![Object::from(&fstat(&dir)?)];
    for part in parent
        .strip_prefix("/")
        .map_err(|_| Errno::INVAL)?
        .components()
    {
        let Component::Normal(name) = part else {
            return Err(Errno::INVAL);
        };
        dir = openat(&dir, name, DIRECTORY, Mode::empty())?;
        parents.push(Object::from(&fstat(&dir)?));
    }
    Ok((dir, parents))
}
