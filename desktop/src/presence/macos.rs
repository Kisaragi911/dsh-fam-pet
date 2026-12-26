use super::{Feed, Snapshot};
use std::{
    env,
    fs::{self, DirBuilder, File, OpenOptions, Permissions},
    io::{self, ErrorKind, Read, Write},
    os::unix::{
        fs::{DirBuilderExt, FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt},
        io::AsRawFd,
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

fn uid() -> u32 {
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

fn endpoint() -> io::Result<PathBuf> {
    let file = support()?.join("desktop.sock");
    // Keep in sync with lib/macos.js. Darwin sun_path includes the trailing NUL.
    if file.as_os_str().len() < 104 {
        return Ok(file);
    }
    let dir = PathBuf::from(format!("/private/tmp/fam-pet-{}", uid()));
    private_dir(&dir)?;
    Ok(dir.join("desktop.sock"))
}

// The lock is released by the kernel even on a crash. Only the new owner may
// remove an abandoned socket. Never unlink a symlink or a regular file.
pub struct Endpoint {
    path: PathBuf,
    inode: u64,
    _lock: File,
}

impl Endpoint {
    fn bind(path: PathBuf) -> io::Result<(Self, UnixListener)> {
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

    pub fn start(feed: Feed) -> io::Result<Self> {
        let (owner, listener) = Self::bind(endpoint()?)?;
        thread::Builder::new()
            .name("dsh-pet".into())
            .spawn(move || {
                for connection in listener.incoming() {
                    match connection {
                        Ok(mut stream) => receive(&mut stream, &feed),
                        Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
            })?;
        Ok(owner)
    }

    pub fn cleanup(&self) {
        if fs::symlink_metadata(&self.path)
            .is_ok_and(|m| m.file_type().is_socket() && m.ino() == self.inode)
        {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn receive(stream: &mut UnixStream, feed: &Feed) {
    let (mut user, mut group) = (0, 0);
    // SAFETY: stream and both output pointers are live for the duration of the call.
    if unsafe { libc::getpeereid(stream.as_raw_fd(), &mut user, &mut group) } != 0 || user != uid()
    {
        return;
    }
    let budget = Duration::from_millis(220);
    if stream.set_write_timeout(Some(budget)).is_err() || stream.write_all(b"fam-pet/1\n").is_err()
    {
        return;
    }
    let start = Instant::now();
    let mut buf = [0u8; 2048];
    let mut len = 0;
    while len < buf.len() {
        let Some(left) = budget.checked_sub(start.elapsed()) else {
            return;
        };
        if stream.set_read_timeout(Some(left)).is_err() {
            return;
        }
        let Ok(n) = stream.read(&mut buf[len..]) else {
            return;
        };
        if n == 0 {
            return;
        }
        len += n;
        if buf[..len].contains(&b'\n') {
            if buf[len - 1] != b'\n' {
                return;
            }
            let Ok(data) = serde_json::from_slice::<Snapshot>(&buf[..len]) else {
                return;
            };
            if data.percent.unwrap_or_default() <= 100
                && data.title.as_ref().is_none_or(|s| s.chars().count() <= 120)
            {
                if let Ok(mut slot) = feed.0.lock() {
                    *slot = Some((Instant::now(), data));
                }
            }
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_recovery_permissions_and_node_heartbeat() {
        let dir = PathBuf::from(format!(
            "/private/tmp/fam-test-{}-{}",
            uid(),
            std::process::id()
        ));
        DirBuilder::new().mode(0o700).create(&dir).unwrap();
        let path = dir.join("desktop.sock");
        fs::write(&path, "untouched").unwrap();
        assert!(Endpoint::bind(path.clone()).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "untouched");
        fs::remove_file(&path).unwrap();
        drop(UnixListener::bind(&path).unwrap()); // Crash before cleanup.
        let (owner, listener) = Endpoint::bind(path.clone()).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().mode() & 0o777, 0o600);
        assert!(Endpoint::bind(path.clone()).is_err());
        let feed = Feed::default();
        let server = feed.clone();
        let worker = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            receive(&mut stream, &server);
        });
        let status = std::process::Command::new("node")
            .args([
                "--input-type=module",
                "-e",
                r#"
                import {probeDesktop,createDesktopBridge} from '../lib/desktop.js'
                const runtime={focusSessionId:'private-id',workMode:'thinking',tools:{ok:1,fail:2},
                  spend:{tokensToday:10,today:3.5},errors:{count:1},compaction:{seq:2},turnEndSeq:3}
                let clock=0
                const bridge=createDesktopBridge({runtime,rollDay(){}},
                  s=>clock ? probeDesktop(process.argv[1],s) : false,()=>clock)
                await bridge.fromPage('62',encodeURIComponent('后台'))
                clock=8000
                if(!await bridge.tick())process.exitCode=1
            "#,
            ])
            .arg(&path)
            .status()
            .unwrap();
        owner.cleanup();
        assert!(!path.exists());
        assert!(status.success());
        worker.join().unwrap();
        let data = feed.latest().unwrap();
        assert_eq!(data.title.as_deref(), Some("后台"));
        assert_eq!(data.percent, Some(62));
        assert!(data.running);
        assert!(!serde_json::to_string(&data).unwrap().contains("private-id"));
        feed.0.lock().unwrap().as_mut().unwrap().0 -= Duration::from_secs(13);
        assert!(feed.latest().is_none());
        drop(owner);
        fs::remove_file(path.with_extension("lock")).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn rejects_unexpected_fields_and_oversized_packets() {
        let feed = Feed::default();
        let frame = |percent, extra: &str| {
            format!(
                r#"{{"running":true,"tokens":0,"ok":0,"fail":0,"errors":0,"compact":0,"end":0,"interrupted":false,"percent":{percent}{extra}}}"#
            )
        };
        for packet in [
            frame(101, ""),
            frame(5, r#","sessionId":"private""#),
            "a".repeat(2049),
        ] {
            let (mut client, mut server) = UnixStream::pair().unwrap();
            writeln!(client, "{packet}").unwrap();
            receive(&mut server, &feed);
            assert!(feed.latest().is_none());
        }
    }
}
