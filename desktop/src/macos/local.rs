use std::{
    env,
    fs::{self, DirBuilder, File, OpenOptions, Permissions},
    io::{self, ErrorKind},
    os::unix::{
        fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt},
        io::AsRawFd,
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    thread,
};

pub(crate) fn uid() -> u32 {
    // SAFETY: no pointers or preconditions.
    unsafe { libc::geteuid() }
}

pub fn private_dir(path: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(path)?;
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_dir() || meta.uid() != uid() || meta.mode() & 0o077 != 0 {
        return Err(ErrorKind::PermissionDenied.into());
    }
    Ok(())
}

pub fn support() -> io::Result<PathBuf> {
    let dir = env::home_dir()
        .ok_or(ErrorKind::NotFound)?
        .join("Library/Application Support/FemmeSoule");
    private_dir(&dir)?;
    Ok(dir)
}

pub(crate) fn endpoint(name: &str) -> io::Result<PathBuf> {
    let file = support()?.join(name);
    // Keep in sync with lib/macos.js. Darwin sun_path includes the trailing NUL.
    if file.as_os_str().len() < 104 {
        return Ok(file);
    }
    let dir = PathBuf::from(format!("/private/tmp/fam-pet-{}", uid()));
    private_dir(&dir)?;
    Ok(dir.join(name))
}

// The lock is released by the kernel even on a crash. Only the new owner may
// remove an abandoned socket. Never unlink a symlink or a regular file.
pub struct Endpoint {
    path: PathBuf,
    inode: u64,
    _lock: File,
}

impl Endpoint {
    pub(crate) fn bind(path: PathBuf) -> io::Result<(Self, UnixListener)> {
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .mode(0o600)
            .open(path.with_extension("lock"))?;
        if !lock.metadata()?.is_file() {
            return Err(ErrorKind::PermissionDenied.into());
        }
        lock.try_lock().map_err(io::Error::from)?;
        match fs::symlink_metadata(&path) {
            Ok(m) if m.file_type().is_socket() && m.uid() == uid() => {
                match UnixStream::connect(&path) {
                    Err(e) if e.kind() == ErrorKind::ConnectionRefused => fs::remove_file(&path)?,
                    _ => return Err(ErrorKind::AddrInUse.into()),
                }
            }
            Ok(_) => return Err(ErrorKind::AlreadyExists.into()),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        let listener = UnixListener::bind(&path)?;
        fs::set_permissions(&path, Permissions::from_mode(0o600))?;
        let inode = fs::symlink_metadata(&path)?.ino();
        Ok((
            Self {
                path,
                inode,
                _lock: lock,
            },
            listener,
        ))
    }

    pub fn cleanup(&self) {
        if fs::symlink_metadata(&self.path)
            .is_ok_and(|m| m.file_type().is_socket() && m.ino() == self.inode)
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn same_user(stream: &UnixStream) -> bool {
    let (mut user, mut group) = (0, 0);
    // SAFETY: stream and both output pointers are live for the duration of the call.
    let status = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut user, &mut group) };
    status == 0 && user == uid()
}

pub(crate) fn listen(
    listener: UnixListener,
    name: &str,
    handle: impl Fn(&mut UnixStream) + Send + 'static,
) -> io::Result<()> {
    thread::Builder::new().name(name.into()).spawn(move || {
        for connection in listener.incoming() {
            match connection {
                Ok(mut stream) if same_user(&stream) => handle(&mut stream),
                Ok(_) => {}
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
    })?;
    Ok(())
}
