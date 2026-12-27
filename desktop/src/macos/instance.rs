// A second executable can be launched directly, without a LaunchServices
// reopen event. Elect an owner before initializing AppKit or the WebView.
use super::{
    local::{endpoint, listen, Endpoint},
    reveal,
};
use std::{
    io::{self, ErrorKind, Read, Write},
    os::unix::net::{UnixListener, UnixStream},
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};
use tauri::WebviewWindow;

pub struct Instance(Endpoint);

impl Instance {
    pub fn start() -> io::Result<Option<(Self, UnixListener)>> {
        Self::claim(endpoint("wake.sock")?)
    }

    fn claim(path: PathBuf) -> io::Result<Option<(Self, UnixListener)>> {
        // A launch during startup or shutdown may see the lock before the
        // socket exists. Retry briefly. A pending connection queues the wake.
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            match Endpoint::bind(path.clone()) {
                Ok((owner, listener)) => return Ok(Some((Self(owner), listener))),
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::AddrInUse) => {
                    match UnixStream::connect(&path) {
                        Ok(mut stream) => {
                            // A closing listener can still accept a connection.
                            // Only retire after a live owner queued our request.
                            stream.set_read_timeout(Some(Duration::from_millis(450)))?;
                            let mut ack = [0u8; 1];
                            if stream.read_exact(&mut ack).is_ok() && ack == [1] {
                                return Ok(None);
                            }
                        }
                        Err(e)
                            if matches!(
                                e.kind(),
                                ErrorKind::NotFound
                                    | ErrorKind::ConnectionRefused
                                    | ErrorKind::ConnectionReset
                            ) => {}
                        Err(e) => return Err(e),
                    }
                    thread::sleep(Duration::from_millis(15));
                }
                Err(e) => return Err(e),
            }
        }
        Err(ErrorKind::TimedOut.into())
    }

    pub fn listen(listener: UnixListener, window: WebviewWindow) -> io::Result<()> {
        listen(listener, "pet-reopen", move |stream| {
            let win = window.clone();
            if window.run_on_main_thread(move || reveal(&win)).is_ok() {
                let _ = stream.write_all(&[1]);
            }
        })
    }

    pub fn cleanup(&self) {
        self.0.cleanup();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn second_launch_queues_wake_and_a_crashed_owner_can_restart() {
        let dir = PathBuf::from(format!("/private/tmp/fam-wake-{}", std::process::id()));
        super::super::local::private_dir(&dir).unwrap();
        let path = dir.join("wake.sock");
        let (first, listener) = Instance::claim(path.clone()).unwrap().unwrap();
        let pending = path.clone();
        let launcher = thread::spawn(move || Instance::claim(pending).unwrap().is_none());
        // Drop one connection without an acknowledgement to simulate a
        // retiring owner, then verify that the second process retries.
        drop(listener.accept().unwrap());
        let (mut stream, _) = listener.accept().unwrap();
        stream.write_all(&[1]).unwrap();
        assert!(launcher.join().unwrap());
        drop(stream);
        drop(listener);
        drop(first);
        let (next, _) = Instance::claim(path.clone()).unwrap().unwrap();
        next.cleanup();
        assert!(!path.exists());
        fs::remove_file(path.with_extension("lock")).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
