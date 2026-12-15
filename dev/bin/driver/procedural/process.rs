use crate::fasthash::HashMap;
use std::io::{self, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::{
    fs::DirBuilderExt,
    net::{UnixListener, UnixStream},
};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use super::{
    Reader, Writer,
    protocol::{self, tag},
};

const POLL: Duration = Duration::from_millis(2);

pub(super) struct Process {
    child: Child,
    socket: Option<UnixStream>,
    frame: Vec<u8>,
}

impl Process {
    pub(super) fn start(
        binary: &Path,
        environment: &HashMap<String, String>,
        deadline: Instant,
    ) -> Result<Self, String> {
        let start_error = |error| format!("cannot start host: {error}");
        let dir = SocketDir::new().map_err(start_error)?;
        let path = dir.0.join("socket");
        let listener = UnixListener::bind(&path).map_err(start_error)?;
        listener.set_nonblocking(true).map_err(start_error)?;
        let stderr = io::stderr()
            .as_fd()
            .try_clone_to_owned()
            .map_err(start_error)?;
        let child = Command::new(binary)
            .arg(path)
            .envs(environment)
            .stdin(Stdio::null())
            .stdout(Stdio::from(stderr))
            .spawn()
            .map_err(start_error)?;
        let mut host = Self {
            child,
            socket: None,
            frame: Vec::new(),
        };
        host.socket = Some(loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    if host.child.try_wait().map_err(start_error)?.is_some() {
                        return Err("the host exited before connecting".into());
                    }
                    std::thread::sleep(remaining(deadline).map_err(describe_io)?.min(POLL));
                }
                Err(error) => return Err(start_error(error)),
            }
        });
        Ok(host)
    }

    pub(super) fn send(&mut self, writer: Writer, deadline: Instant) -> Result<(), String> {
        let frame = writer.frame().map_err(describe_io)?;
        Timed {
            socket: self.socket.as_ref().unwrap(),
            deadline,
        }
        .write_all(&frame)
        .map_err(describe_io)
    }

    pub(super) fn receive(&mut self, deadline: Instant) -> Result<Reader<'_>, String> {
        let mut timed = Timed {
            socket: self.socket.as_ref().unwrap(),
            deadline,
        };
        let mut prefix = [0; 4];
        timed.read_exact(&mut prefix).map_err(describe_io)?;
        let len = u32::from_le_bytes(prefix) as usize;
        if !(1..=protocol::MAX_FRAME).contains(&len) {
            return Err("invalid frame length from procedural macro host".into());
        }
        self.frame.resize(len, 0);
        timed.read_exact(&mut self.frame).map_err(describe_io)?;
        Ok(Reader::new(&self.frame))
    }

    pub(super) fn shutdown(&mut self) {
        let deadline = Instant::now() + Duration::from_millis(40);
        if self.send(Writer::new(tag::SHUTDOWN), deadline).is_ok() {
            while let Ok(None) = self.child.try_wait() {
                let Ok(left) = remaining(deadline) else { break };
                std::thread::sleep(left.min(POLL));
            }
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None) | Err(_)) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

struct Timed<'a> {
    socket: &'a UnixStream,
    deadline: Instant,
}

impl Read for Timed<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.socket
            .set_read_timeout(Some(remaining(self.deadline)?))?;
        self.socket.read(buf)
    }
}

impl Write for Timed<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.socket
            .set_write_timeout(Some(remaining(self.deadline)?))?;
        self.socket.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn remaining(deadline: Instant) -> io::Result<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|left| !left.is_zero())
        .ok_or_else(|| io::Error::from(io::ErrorKind::TimedOut))
}

pub(super) fn describe_io(error: io::Error) -> String {
    match error.kind() {
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => "the host timed out".into(),
        io::ErrorKind::UnexpectedEof
        | io::ErrorKind::BrokenPipe
        | io::ErrorKind::ConnectionReset => {
            "the host exited during procedural macro expansion".into()
        }
        _ => format!("procedural macro host protocol: {error}"),
    }
}

struct SocketDir(PathBuf);

impl SocketDir {
    fn new() -> io::Result<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let tmp = std::env::temp_dir();
        let mut builder = std::fs::DirBuilder::new();
        builder.mode(0o700);
        loop {
            let nonce = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = tmp.join(format!("rgm-pm-{}-{nonce}", std::process::id()));
            match builder.create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
    }
}

impl Drop for SocketDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.0.join("socket"));
        let _ = std::fs::remove_dir(&self.0);
    }
}
