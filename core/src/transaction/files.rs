//! All mutations use a pinned parent and internal, single-component names.
use super::*;
use rustix::fs::{self, AtFlags, Mode, OFlags};
use std::{
    fs::File,
    io::{Read, Write},
    os::unix::fs::MetadataExt,
};

pub(super) const LIMIT: u64 = 8 * 1024 * 1024;
const DIR: OFlags = OFlags::DIRECTORY
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC)
    .union(OFlags::RDONLY);
fn io<T, E>(result: std::result::Result<T, E>) -> Result<T> {
    result.map_err(|_| Error::Storage)
}
fn owner() -> u32 {
    rustix::process::geteuid().as_raw()
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Clone, Copy)]
pub(super) struct Id(u64, u64);
fn identity(m: &std::fs::Metadata) -> Id {
    Id(m.dev(), m.ino())
}

#[derive(Serialize, Deserialize, PartialEq, Eq, Clone)]
pub(super) struct Stamp {
    pub id: Id,
    pub mode: u32,
    pub gid: u32,
    time: (i64, i64),
    pub hash: String,
}
pub(super) struct Dir(File);
impl Dir {
    pub fn open(path: &Path) -> Result<Self> {
        if !path.is_absolute()
            || path.parent().is_none()
            || path.to_str().is_none()
            || io(path.canonicalize())?.as_os_str() != path.as_os_str()
        {
            return Err(Error::Storage);
        }
        let mut dir = Self(io(File::open("/"))?);
        for part in path.iter().skip(1) {
            dir = Self(io(fs::openat(&dir.0, part, DIR, Mode::empty()))?.into());
            for marker in [".git", ".hg", ".svn"] {
                if !matches!(
                    fs::statat(&dir.0, marker, AtFlags::SYMLINK_NOFOLLOW),
                    Err(rustix::io::Errno::NOENT)
                ) {
                    return Err(Error::Storage);
                }
            }
        }
        Ok(dir)
    }
    pub fn id(&self) -> Result<Id> {
        Ok(identity(&io(self.0.metadata())?))
    }
    pub fn private(&self) -> Result<()> {
        let m = io(self.0.metadata())?;
        if m.uid() != owner() || m.mode() & 0o7777 != 0o700 {
            return Err(Error::Storage);
        }
        Ok(())
    }
    pub fn destination(&self) -> Result<()> {
        let m = io(self.0.metadata())?;
        if m.uid() != owner() || m.mode() & 0o022 != 0 {
            return Err(Error::Storage);
        }
        Ok(())
    }
    pub fn lock(&self) -> Result<()> {
        io(fs::flock(
            &self.0,
            fs::FlockOperation::NonBlockingLockExclusive,
        ))
    }
    pub fn run(&self, name: &str, create: bool) -> Result<Self> {
        validate_id(name)?;
        if create {
            match fs::mkdirat(&self.0, name, Mode::RWXU) {
                Err(rustix::io::Errno::EXIST) => return Err(Error::Replay),
                other => io(other)?,
            }
            io(self.0.sync_all())?;
        }
        let dir = Self(io(fs::openat(&self.0, name, DIR, Mode::empty()))?.into());
        dir.private()?;
        Ok(dir)
    }
    pub fn read(&self, name: &str) -> Result<Option<(Stamp, Vec<u8>)>> {
        let stat = match fs::statat(&self.0, name, AtFlags::SYMLINK_NOFOLLOW) {
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            other => io(other)?,
        };
        if !fs::FileType::from_raw_mode(stat.st_mode).is_file() {
            return Err(Error::Storage);
        }
        // Case-folding filesystems can resolve a different directory entry.
        if !io(fs::Dir::read_from(&self.0))?
            .any(|entry| entry.is_ok_and(|e| e.file_name().to_bytes() == name.as_bytes()))
        {
            return Err(Error::Storage);
        }
        let file = File::from(io(fs::openat(
            &self.0,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
            Mode::empty(),
        ))?);
        let check = || {
            let m = io(file.metadata())?;
            if !m.is_file()
                || m.nlink() != 1
                || m.uid() != owner()
                || m.mode() & 0o7000 != 0
                || m.len() > LIMIT
                || m.ino() != stat.st_ino
            {
                return Err(Error::Storage);
            }
            Ok((
                identity(&m),
                m.mode() & 0o777,
                m.gid(),
                (m.ctime(), m.ctime_nsec()),
            ))
        };
        let (id, mode, gid, time) = check()?;
        let mut bytes = vec![];
        io((&file).take(LIMIT + 1).read_to_end(&mut bytes))?;
        if bytes.len() as u64 > LIMIT || (id, mode, gid, time) != check()? {
            return Err(Error::Stale);
        }
        Ok(Some((
            Stamp {
                id,
                mode,
                gid,
                time,
                hash: hash(&bytes),
            },
            bytes,
        )))
    }
    pub fn required(&self, name: &str) -> Result<Vec<u8>> {
        let (stamp, bytes) = self.read(name)?.ok_or(Error::Recovery)?;
        if stamp.mode != 0o600 {
            return Err(Error::Storage);
        }
        Ok(bytes)
    }
    fn create_private(&self, name: &str) -> Result<File> {
        Ok(File::from(io(fs::openat(
            &self.0,
            name,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC | OFlags::NOFOLLOW,
            Mode::RUSR | Mode::WUSR,
        ))?))
    }
    fn write(&self, name: &str, bytes: &[u8], mode: u32, group: Option<u32>) -> Result<Id> {
        if bytes.len() as u64 > LIMIT {
            return Err(Error::Storage);
        }
        let mut file = self.create_private(name)?;
        // Set the approved group before writing private bytes or enabling group access.
        if let Some(gid) = group
            && io(file.metadata())?.gid() != gid
        {
            if gid == u32::MAX {
                return Err(Error::Storage);
            }
            io(fs::fchown(
                &file,
                None,
                Some(rustix::process::Gid::from_raw(gid)),
            ))?;
        }
        io(file.write_all(bytes))?;
        io(fs::fchmod(&file, Mode::from_raw_mode(mode as _)))?;
        io(file.sync_all())?;
        io(self.0.sync_all())?;
        Ok(identity(&io(file.metadata())?))
    }
    pub fn save(&self, name: &str, bytes: &[u8]) -> Result<()> {
        // A crash can leave a pending file, never a partial published record.
        let pending = format!(".pending-{name}");
        self.write(&pending, bytes, 0o600, None)?;
        io(fs::renameat_with(
            &self.0,
            pending.as_str(),
            &self.0,
            name,
            fs::RenameFlags::NOREPLACE,
        ))?;
        io(self.0.sync_all())
    }
    pub fn replace(
        &self,
        name: &str,
        temp: &str,
        content: Option<&[u8]>,
        target: &Target,
        guard: impl FnOnce(Option<Id>, &dyn Fn() -> Result<()>) -> Result<()>,
    ) -> Result<()> {
        if let Some(bytes) = content {
            let id = self.write(temp, bytes, target.mode, target.group)?;
            let result = (|| {
                guard(Some(id), &|| {
                    let (stamp, read) = self.read(temp)?.ok_or(Error::Stale)?;
                    if id != stamp.id
                        || read != bytes
                        || stamp.mode != target.mode
                        || target.group.is_some_and(|gid| stamp.gid != gid)
                    {
                        return Err(Error::Stale);
                    }
                    Ok(())
                })?;
                if target.before.is_none() {
                    io(fs::renameat_with(
                        &self.0,
                        temp,
                        &self.0,
                        name,
                        fs::RenameFlags::NOREPLACE,
                    ))
                } else {
                    io(fs::renameat(&self.0, temp, &self.0, name))
                }
            })();
            if result.is_err()
                && self
                    .read(temp)
                    .is_ok_and(|entry| entry.is_some_and(|(s, _)| s.id == id))
            {
                let _ = fs::unlinkat(&self.0, temp, AtFlags::empty());
            }
            result?;
        } else {
            guard(None, &|| Ok(()))?;
            io(fs::unlinkat(&self.0, name, AtFlags::empty()))?;
        }
        io(self.0.sync_all())
    }
}

/// Pin the directory and file until the review closes. A failed write
/// must also release the copy without claiming an existing file.
pub struct ReviewCopy {
    dir: Dir,
    name: String,
    file: File,
}
impl ReviewCopy {
    pub fn name(&self) -> &str {
        &self.name
    }
}
impl Drop for ReviewCopy {
    fn drop(&mut self) {
        if let Ok(meta) = self.file.metadata()
            && let Ok(Some((stamp, _))) = self.dir.read(&self.name)
            && stamp.id == identity(&meta)
        {
            let _ = fs::unlinkat(&self.dir.0, self.name.as_str(), AtFlags::empty());
        }
    }
}
impl Plan {
    pub fn review_copy(&self, state: &Path) -> Result<ReviewCopy> {
        let dir = Dir::open(state)?;
        dir.private()?;
        if self.body.state != state
            || dir.id()? != self.body.state_id
            || Plan::new(self.body.clone())?.digest != self.digest
        {
            return Err(Error::Stale);
        }
        let name = format!("review-{}.json", self.digest);
        let bytes = encode(self)?;
        if bytes.len() as u64 > LIMIT {
            return Err(Error::Storage);
        }
        let file = dir.create_private(&name)?;
        let mut copy = ReviewCopy { dir, name, file };
        io(copy.file.write_all(&bytes))?;
        io(copy.file.sync_all())?;
        if copy.dir.required(&copy.name)? != bytes {
            return Err(Error::Stale);
        }
        Ok(copy)
    }
}
