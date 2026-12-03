//! Procedural-macro host builds: which guest is the session's macro crate,
//! and the interface and harness files its first session writes.
use rustgm::expand::config::Config;
use rustgm::expand::procedural::codec::{self, Reader, Writer, tag};
use rustgm::expand::procedural::{Interface, Transport, harness, interface, valid_identity};
use rustgm::support::edition::Edition;
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Options {
    crate_name: Option<String>,
    identity: Option<String>,
    interface: Option<String>,
    harness: Option<String>,
    /// The macro crate's edition, fixed when the guests are configured.
    edition: Option<Edition>,
}
fn once(slot: &mut Option<String>, option: &str, value: Option<String>) -> Result<(), String> {
    if slot.is_some() {
        return Err(format!("duplicate {option}"));
    }
    *slot = Some(value.ok_or_else(|| format!("{option} requires a value"))?);
    Ok(())
}
impl Options {
    pub fn consume(
        &mut self,
        arg: &str,
        args: &mut impl Iterator<Item = String>,
    ) -> Result<bool, String> {
        match arg {
            "--proc-macro-crate" => once(&mut self.crate_name, arg, args.next())?,
            "--proc-macro-identity" => once(&mut self.identity, arg, args.next())?,
            "--proc-macro-interface-output" => once(&mut self.interface, arg, args.next())?,
            "--proc-macro-harness-output" => once(&mut self.harness, arg, args.next())?,
            _ => return Ok(false),
        }
        Ok(true)
    }
    /// Whether this session writes a host's interface instead of a view.
    pub const fn writes_interface(&self) -> bool {
        self.interface.is_some()
    }
    /// The interface session needs every option and the expansion view; the
    /// host session names only the macro crate.
    pub fn validate(
        &self,
        mode: &str,
        guests: &[rustgm::support::crates::Guest],
    ) -> Result<(), String> {
        let outputs = [&self.identity, &self.interface, &self.harness];
        let Some(name) = &self.crate_name else {
            return if outputs.iter().any(|output| output.is_some()) {
                Err("procedural-macro interface options require --proc-macro-crate".into())
            } else {
                Ok(())
            };
        };
        let Some(position) = guests.iter().position(|guest| guest.name() == name) else {
            return Err(format!(
                "--proc-macro-crate {name}: no --source-guest names this crate"
            ));
        };
        if outputs.iter().any(|output| output.is_some()) {
            if !outputs.iter().all(|output| output.is_some()) {
                return Err("an interface session requires --proc-macro-identity, --proc-macro-interface-output and --proc-macro-harness-output".into());
            }
            if mode != "--emit-expanded-crate" || position + 1 != guests.len() {
                return Err("an interface session expands the graph whose final guest is the macro crate (--emit-expanded-crate)".into());
            }
            if !self.identity.as_deref().is_some_and(valid_identity) {
                return Err(
                    "--proc-macro-identity must be 1-256 letters, digits, `_`, `-` or `.`".into(),
                );
            }
        }
        Ok(())
    }
    /// Give the macro crate its cfg scope with `proc_macro` set. Runs once the
    /// session's own settings are complete, as guest scopes do.
    pub fn configure(&mut self, config: &mut Config, guests: &[rustgm::support::crates::Guest]) {
        let Some(name) = &self.crate_name else {
            return;
        };
        self.edition = guests
            .iter()
            .find(|guest| guest.name() == name)
            .and_then(rustgm::support::crates::Guest::edition)
            .or(Some(config.edition()));
        config.crate_scope(name).set_proc_macro();
    }
    /// Write the macro crate's interface and harness crate.
    pub fn write(&self, report: &rustgm::resolve::expansion::Report) -> Result<(), String> {
        let (
            Some(crate_name),
            Some(identity),
            Some(interface_path),
            Some(harness_path),
            Some(edition),
        ) = (
            &self.crate_name,
            &self.identity,
            &self.interface,
            &self.harness,
            self.edition,
        )
        else {
            return Err("procedural-macro interface session is incomplete".into());
        };
        let entries = report
            .procedural_entries()
            .map_err(|error| report.diagnostic(error).to_string())?;
        let value = Interface {
            crate_name: crate_name.clone(),
            edition,
            identity: identity.clone(),
            entries,
        };
        let text = interface::render(&value).map_err(str::to_owned)?;
        let source = harness::source(&value).map_err(str::to_owned)?;
        fs::write(interface_path, text).map_err(|error| format!("{interface_path}: {error}"))?;
        fs::write(harness_path, source).map_err(|error| format!("{harness_path}: {error}"))
    }
}

/// The target-side options: the procedural-macro crates a compilation names.
#[derive(Default)]
pub struct Targets {
    /// `ALIAS=INTERFACE` in command-line order.
    externs: Vec<(String, String)>,
    /// `ALIAS=EXECUTABLE`.
    hosts: Vec<(String, String)>,
    timeout: Option<Duration>,
}
fn pair(option: &str, value: Option<String>) -> Result<(String, String), String> {
    let value = value.ok_or_else(|| format!("{option} requires ALIAS=PATH"))?;
    let (alias, path) = value
        .split_once('=')
        .filter(|(alias, path)| !alias.is_empty() && !path.is_empty())
        .ok_or_else(|| format!("{option} requires ALIAS=PATH"))?;
    Ok((alias.to_owned(), path.to_owned()))
}
impl Targets {
    pub fn consume(
        &mut self,
        arg: &str,
        args: &mut impl Iterator<Item = String>,
    ) -> Result<bool, String> {
        match arg {
            "--proc-macro-extern" => self.externs.push(pair(arg, args.next())?),
            "--proc-macro-host" => self.hosts.push(pair(arg, args.next())?),
            "--proc-macro-timeout" => {
                let seconds: u64 = args
                    .next()
                    .and_then(|value| value.parse().ok())
                    .filter(|&seconds| (1..=3600).contains(&seconds))
                    .ok_or("--proc-macro-timeout requires 1-3600 seconds")?;
                self.timeout = Some(Duration::from_secs(seconds));
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
    /// Read every interface and give the session its procedural crates.
    pub fn configure(&self, config: &mut Config) -> Result<(), String> {
        let mut crates = Vec::with_capacity(self.externs.len());
        for (alias, path) in &self.externs {
            if crates
                .iter()
                .any(|named: &rustgm::expand::procedural::Extern| &named.alias == alias)
            {
                return Err(format!("--proc-macro-extern {alias}: duplicate alias"));
            }
            let text = fs::read_to_string(path).map_err(|error| format!("{path}: {error}"))?;
            let interface = interface::parse(&text).map_err(|error| format!("{path}: {error}"))?;
            crates.push(rustgm::expand::procedural::Extern {
                alias: alias.clone(),
                interface,
            });
        }
        for (alias, _) in &self.hosts {
            if !self.externs.iter().any(|(named, _)| named == alias) {
                return Err(format!(
                    "--proc-macro-host {alias}: no --proc-macro-extern names it"
                ));
            }
        }
        if !crates.is_empty() {
            config.set_procedural_crates(crates);
        }
        Ok(())
    }
    /// The hosts, in the order of the session's procedural crates.
    pub fn hosts(&self, config: &Config) -> Hosts {
        let crates = config.procedural_crates();
        Hosts {
            hosts: crates
                .iter()
                .map(|named| Host {
                    path: self
                        .hosts
                        .iter()
                        .rev()
                        .find(|(alias, _)| *alias == named.alias)
                        .map(|(_, path)| PathBuf::from(path)),
                    identity: named.interface.identity.clone(),
                    entries: named.interface.entries.len(),
                    running: None,
                })
                .collect(),
            timeout: self.timeout.unwrap_or(Duration::from_secs(120)),
        }
    }
}

struct Host {
    path: Option<PathBuf>,
    identity: String,
    entries: usize,
    running: Option<Running>,
}
struct Running {
    child: Child,
    connection: UnixStream,
    directory: PathBuf,
}
impl Drop for Running {
    fn drop(&mut self) {
        if let Ok(frame) = Writer::new(tag::SHUTDOWN).finish() {
            let _ = self.connection.write_all(&frame);
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < deadline {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.directory);
    }
}

/// The session's host processes, one per procedural crate, each started on
/// its crate's first expansion and kept until the compilation ends.
pub struct Hosts {
    hosts: Vec<Host>,
    timeout: Duration,
}
impl Hosts {
    fn host(&mut self, krate: usize) -> Result<&mut Host, String> {
        self.hosts
            .get_mut(krate)
            .ok_or_else(|| "unknown procedural-macro crate".to_owned())
    }
    fn start(host: &mut Host, krate: usize, timeout: Duration) -> Result<Running, String> {
        let path = host
            .path
            .clone()
            .ok_or("no --proc-macro-host names this crate's executable")?;
        let directory =
            std::env::temp_dir().join(format!("rustgm-proc-macro-{}-{krate}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(&directory).map_err(|error| format!("host scratch: {error}"))?;
        let socket = directory.join("socket");
        let listener =
            UnixListener::bind(&socket).map_err(|error| format!("host socket: {error}"))?;
        listener
            .set_nonblocking(true)
            .map_err(|error| format!("host socket: {error}"))?;
        let child = Command::new(&path)
            .arg(&socket)
            .stdin(Stdio::null())
            .stdout(Stdio::from(std::io::stderr()))
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|error| format!("cannot start host {}: {error}", path.display()))?;
        let mut running = Running {
            child,
            connection: UnixStream::pair()
                .map_err(|error| format!("host socket: {error}"))?
                .0,
            directory,
        };
        let deadline = Instant::now() + timeout;
        running.connection = loop {
            match listener.accept() {
                Ok((connection, _)) => break connection,
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    if let Some(status) = running.child.try_wait().map_err(|e| e.to_string())? {
                        return Err(format!("the host exited before connecting ({status})"));
                    }
                    if Instant::now() >= deadline {
                        return Err("the host did not connect in time".into());
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(error) => return Err(format!("host socket: {error}")),
            }
        };
        running
            .connection
            .set_nonblocking(false)
            .map_err(|error| format!("host socket: {error}"))?;
        let hello = receive(&mut running, timeout)?;
        let (frame, mut reader) = Reader::new(&hello).map_err(str::to_owned)?;
        let greeting = (|| {
            let version = reader.word()?;
            let identity = reader.text()?;
            let entries = reader.word()?;
            reader.end()?;
            Ok::<_, &'static str>((version, identity, entries))
        })()
        .map_err(str::to_owned)?;
        if frame != tag::HELLO || greeting.0 != codec::VERSION {
            return Err("the host does not speak this protocol version".into());
        }
        if greeting.1 != host.identity || usize::try_from(greeting.2).ok() != Some(host.entries) {
            return Err("the host and the interface describe different builds".into());
        }
        Ok(running)
    }
}

/// One payload from a running host, within the timeout.
fn receive(running: &mut Running, timeout: Duration) -> Result<Vec<u8>, String> {
    let failed = |running: &mut Running, error: std::io::Error| {
        if error.kind() == ErrorKind::WouldBlock || error.kind() == ErrorKind::TimedOut {
            return "the host timed out".to_owned();
        }
        let deadline = Instant::now() + Duration::from_millis(500);
        while Instant::now() < deadline {
            if let Ok(Some(status)) = running.child.try_wait() {
                return format!("the host exited ({status})");
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        format!("the host stopped answering: {error}")
    };
    running
        .connection
        .set_read_timeout(Some(timeout))
        .map_err(|error| error.to_string())?;
    let mut header = [0; 4];
    if let Err(error) = running.connection.read_exact(&mut header) {
        return Err(failed(running, error));
    }
    let size = codec::payload_length(header).map_err(str::to_owned)?;
    let mut payload = vec![0; size];
    if let Err(error) = running.connection.read_exact(&mut payload) {
        return Err(failed(running, error));
    }
    Ok(payload)
}

impl Transport for Hosts {
    fn send(&mut self, krate: usize, frame: &[u8]) -> Result<(), String> {
        let timeout = self.timeout;
        let host = self.host(krate)?;
        if host.running.is_none() {
            host.running = Some(Self::start(host, krate, timeout)?);
        }
        let result = host
            .running
            .as_mut()
            .ok_or("the host is not running")?
            .connection
            .write_all(frame);
        if let Err(error) = result {
            host.running = None;
            return Err(format!("the host stopped accepting requests: {error}"));
        }
        Ok(())
    }
    fn receive(&mut self, krate: usize) -> Result<Vec<u8>, String> {
        let timeout = self.timeout;
        let host = self.host(krate)?;
        let running = host.running.as_mut().ok_or("the host is not running")?;
        let payload = receive(running, timeout);
        if payload.is_err() {
            // A failed host is replaced at the next expansion.
            host.running = None;
        }
        payload
    }
}
