//! Parallel multi-CGU backend compilation using isolated worker subprocesses.
//!
//! Architectural exception: direct in-process submission (`ObjectWriter::new`)
//! is the default for unsplit and small crates. When explicit
//! `-C codegen-units=N` (`N > 1`) is passed on an optimized build of a large
//! crate, partition count is chosen deterministically from `(N, program)`
//! independent of host CPU count. Scheduling concurrency is completely separate:
//! we respect `CARGO_MAKEFLAGS` / `MAKEFLAGS` jobserver permits and
//! `available_parallelism()`, run serially in-process on 1-CPU hosts or when no
//! spare permit is available, stream packets under an explicit outstanding-byte
//! budget, and always release permits on error or drop.
use std::ffi::OsStr;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex};

use super::super::Error;
use crate::driver::{Failure, SourceFiles};
use crate::names;

/// Cap total concurrent CGU compiles per compiler invocation (parent + workers).
const MAX_WORKERS: usize = 8;

/// Cap total serialized CGU packet bytes held in flight simultaneously across
/// active worker threads (always admits at least one packet to avoid deadlock).
const MAX_OUTSTANDING_PACKET_BYTES: usize = 32 * 1024 * 1024;

/// Linux `O_NONBLOCK` flag for safe non-blocking reads on inherited jobserver
/// pipes or FIFOs.
const O_NONBLOCK: i32 = 0o4000;

/// Resolve the deterministic requested CGU count from explicit
/// `-C codegen-units=N` and optimization level. Never reads host CPU count.
/// Without an explicit `-C codegen-units`, returns `1` (direct in-process).
pub(super) fn resolve_count(requested: Option<usize>, level: u32) -> usize {
    match requested {
        Some(count) if level > 0 => count.max(1),
        _ => 1,
    }
}

#[derive(Debug, PartialEq, Eq)]
enum JobserverConfig {
    None { explicit_jobs: Option<usize> },
    Disabled,
    Pipe { read_fd: u32, write_fd: u32 },
    Fifo(PathBuf),
}

fn parse_makeflags(flags: &str) -> JobserverConfig {
    let mut auth: Option<JobserverConfig> = None;
    let mut explicit_jobs: Option<usize> = None;
    let tokens: Vec<&str> = flags.split_whitespace().collect();
    let mut i = 0;
    while i < tokens.len() {
        let tok = tokens[i];
        if let Some(val) = tok
            .strip_prefix("--jobserver-auth=")
            .or_else(|| tok.strip_prefix("--jobserver-fds="))
        {
            auth = Some(parse_jobserver_auth(val));
        } else if let Some(rest) = tok.strip_prefix("-j") {
            if !rest.is_empty() {
                if let Ok(n) = rest.parse::<usize>() {
                    explicit_jobs = Some(n);
                }
            } else if let Some(next) = tokens.get(i + 1)
                && let Ok(n) = next.parse::<usize>()
            {
                explicit_jobs = Some(n);
                i += 1;
            }
        }
        i += 1;
    }
    auth.unwrap_or(JobserverConfig::None { explicit_jobs })
}

fn parse_jobserver_auth(val: &str) -> JobserverConfig {
    if let Some(path) = val.strip_prefix("fifo:") {
        if path.is_empty() {
            return JobserverConfig::Disabled;
        }
        return JobserverConfig::Fifo(PathBuf::from(path));
    }
    let Some((r_str, w_str)) = val.split_once(',') else {
        return JobserverConfig::Disabled;
    };
    let (Ok(r), Ok(w)) = (r_str.parse::<i32>(), w_str.parse::<i32>()) else {
        return JobserverConfig::Disabled;
    };
    if r < 0 || w < 0 {
        return JobserverConfig::Disabled;
    }
    match (u32::try_from(r), u32::try_from(w)) {
        (Ok(read_fd), Ok(write_fd)) => JobserverConfig::Pipe { read_fd, write_fd },
        _ => JobserverConfig::Disabled,
    }
}

/// RAII lease over jobserver tokens (or local concurrency allowance) for extra
/// worker subprocesses. Always returns every acquired jobserver byte on drop.
struct PermitLease {
    extra_workers: usize,
    write_end: Option<File>,
    tokens: Vec<u8>,
}

impl PermitLease {
    fn acquire(remote_needed: usize) -> Self {
        let cpus = std::thread::available_parallelism()
            .map_or(1, std::num::NonZeroUsize::get)
            .min(MAX_WORKERS);
        let cpu_extra = cpus.saturating_sub(1);
        let want = remote_needed.min(cpu_extra);
        if want == 0 {
            return Self::serial();
        }
        let flags = std::env::var("CARGO_MAKEFLAGS")
            .ok()
            .or_else(|| std::env::var("MAKEFLAGS").ok());
        let Some(flags) = flags else {
            return Self {
                extra_workers: want,
                write_end: None,
                tokens: Vec::new(),
            };
        };
        match parse_makeflags(&flags) {
            JobserverConfig::Disabled => Self::serial(),
            JobserverConfig::None { explicit_jobs } => {
                let extra = explicit_jobs.map_or(want, |jobs| want.min(jobs.saturating_sub(1)));
                Self {
                    extra_workers: extra,
                    write_end: None,
                    tokens: Vec::new(),
                }
            }
            JobserverConfig::Pipe { read_fd, write_fd } => {
                let read_path = PathBuf::from(format!("/proc/self/fd/{read_fd}"));
                let write_path = PathBuf::from(format!("/proc/self/fd/{write_fd}"));
                Self::acquire_from_paths(&read_path, &write_path, want)
            }
            JobserverConfig::Fifo(path) => Self::acquire_from_paths(&path, &path, want),
        }
    }

    fn serial() -> Self {
        Self {
            extra_workers: 0,
            write_end: None,
            tokens: Vec::new(),
        }
    }

    fn acquire_from_paths(read_path: &PathBuf, write_path: &PathBuf, want: usize) -> Self {
        let Ok(mut reader) = OpenOptions::new()
            .read(true)
            .custom_flags(O_NONBLOCK)
            .open(read_path)
        else {
            return Self::serial();
        };
        let Ok(writer) = OpenOptions::new()
            .write(true)
            .custom_flags(O_NONBLOCK)
            .open(write_path)
        else {
            return Self::serial();
        };
        let mut lease = Self {
            extra_workers: 0,
            write_end: Some(writer),
            tokens: Vec::with_capacity(want),
        };
        let mut byte = [0u8; 1];
        for _ in 0..want {
            match reader.read(&mut byte) {
                Ok(1) => lease.tokens.push(byte[0]),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Ok(_) | Err(_) => break,
            }
        }
        lease.extra_workers = lease.tokens.len();
        lease
    }

    fn extra_workers(&self) -> usize {
        self.extra_workers
    }
}

impl Drop for PermitLease {
    fn drop(&mut self) {
        if let Some(mut writer) = self.write_end.take() {
            for &token in &self.tokens {
                let buf = [token];
                for _ in 0..16 {
                    if !matches!(
                        writer.write(&buf),
                        Err(error) if error.kind() == io::ErrorKind::Interrupted
                    ) {
                        break;
                    }
                }
            }
        }
    }
}

struct BudgetState {
    used: usize,
    active: usize,
}

struct PacketBudget {
    state: Mutex<BudgetState>,
    ready: Condvar,
}

impl PacketBudget {
    fn new() -> Self {
        Self {
            state: Mutex::new(BudgetState { used: 0, active: 0 }),
            ready: Condvar::new(),
        }
    }

    fn acquire(&self, bytes: usize) -> PacketBudgetGuard<'_> {
        if let Ok(mut guard) = self.state.lock() {
            while guard.active > 0
                && guard.used.saturating_add(bytes) > MAX_OUTSTANDING_PACKET_BYTES
            {
                match self.ready.wait(guard) {
                    Ok(next) => guard = next,
                    Err(_) => {
                        return PacketBudgetGuard {
                            budget: self,
                            bytes: 0,
                            tracked: false,
                        };
                    }
                }
            }
            guard.used = guard.used.saturating_add(bytes);
            guard.active += 1;
            return PacketBudgetGuard {
                budget: self,
                bytes,
                tracked: true,
            };
        }
        PacketBudgetGuard {
            budget: self,
            bytes: 0,
            tracked: false,
        }
    }
}

struct PacketBudgetGuard<'a> {
    budget: &'a PacketBudget,
    bytes: usize,
    tracked: bool,
}

impl Drop for PacketBudgetGuard<'_> {
    fn drop(&mut self) {
        if self.tracked
            && let Ok(mut guard) = self.budget.state.lock()
        {
            guard.used = guard.used.saturating_sub(self.bytes);
            guard.active = guard.active.saturating_sub(1);
            self.budget.ready.notify_all();
        }
    }
}

struct ChildGuard(Option<Child>);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn run_worker_once(
    exe: &PathBuf,
    spec: &str,
    packet: Vec<u8>,
    budget: &PacketBudget,
) -> io::Result<Vec<u8>> {
    let permit = budget.acquire(packet.len());
    let child = Command::new(exe)
        .arg("--rustgm-compile-cgu")
        .arg(spec)
        .env_remove("CARGO_MAKEFLAGS")
        .env_remove("MAKEFLAGS")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut guard = ChildGuard(Some(child));
    if let Some(mut stdin) = guard.0.as_mut().and_then(|c| c.stdin.take()) {
        // The worker reads stdin completely to EOF before writing anything to
        // stdout, so writing synchronously and closing stdin cannot deadlock.
        stdin.write_all(&packet)?;
        drop(stdin);
    }
    // Release the serialized packet buffer and its outstanding-byte budget
    // before waiting for backend codegen to finish.
    drop(packet);
    drop(permit);
    let Some(child_owned) = guard.0.take() else {
        return Err(io::Error::other("missing CGU worker process"));
    };
    let output = child_owned.wait_with_output()?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(io::Error::other(format!(
            "CGU worker failed ({}): {}",
            output.status,
            stderr.trim()
        )));
    }
    if output.stdout.is_empty() {
        return Err(io::Error::other("CGU worker produced an empty object"));
    }
    Ok(output.stdout)
}

fn bind_io(raw: Vec<u8>, bind_personality: bool) -> io::Result<Vec<u8>> {
    super::bind_object_bytes(raw, bind_personality).map_err(|error| match error {
        Error::Usage(msg) => io::Error::other(msg),
        Error::Compile(_) => io::Error::other("failed binding CGU unwind personality"),
    })
}

/// Compile CGUs `0..cgu_count` using bounded concurrency determined solely by
/// jobserver permits and host CPUs (never changing the CGU partition itself).
/// On a 1-CPU host or when no spare jobserver permit is available, runs all
/// CGUs serially in-process without spawning any child processes or wire
/// serialization. Returns personality-bound ELF objects in exact order `0..N`.
pub(super) fn compile_parallel(
    cgu_count: usize,
    encode_cgu: &(dyn Fn(usize) -> io::Result<Vec<u8>> + Sync),
    compile_local: &(dyn Fn(usize, Box<dyn crate::backend::Backend>) -> io::Result<Vec<u8>> + Sync),
    compile_first: &mut dyn FnMut() -> io::Result<Vec<u8>>,
    files: &dyn SourceFiles,
    level: u32,
    bind_personality: bool,
) -> io::Result<Vec<Vec<u8>>> {
    let remote_count = cgu_count.saturating_sub(1);
    let lease = PermitLease::acquire(remote_count);
    let extra_workers = lease.extra_workers();

    // Serial in-process path: 1-CPU hosts or saturated Cargo jobserver.
    if extra_workers == 0 {
        let mut objects = Vec::with_capacity(cgu_count);
        objects.push(bind_io(compile_first()?, bind_personality)?);
        for index in 1..cgu_count {
            let backend = files.open_backend()?;
            let raw = compile_local(index, backend)?;
            objects.push(bind_io(raw, bind_personality)?);
        }
        return Ok(objects);
    }

    let exe = std::env::current_exe()?;
    let spec = format!("{level}:{}", u8::from(bind_personality));
    let next = AtomicUsize::new(1);
    let failed = AtomicBool::new(false);
    let budget = PacketBudget::new();
    let slots: Vec<Mutex<Option<io::Result<Vec<u8>>>>> =
        (0..remote_count).map(|_| Mutex::new(None)).collect();

    let first_result: io::Result<Vec<u8>> = std::thread::scope(|scope| {
        let drain_remote = || loop {
            if failed.load(Ordering::Acquire) {
                break;
            }
            let index = next.fetch_add(1, Ordering::Relaxed);
            if index >= cgu_count {
                break;
            }
            let outcome =
                encode_cgu(index).and_then(|packet| run_worker_once(&exe, &spec, packet, &budget));
            if outcome.is_err() {
                failed.store(true, Ordering::Release);
            }
            if let Ok(mut slot) = slots[index - 1].lock() {
                *slot = Some(outcome);
            }
        };
        for _ in 0..extra_workers {
            scope.spawn(drain_remote);
        }
        let first = compile_first().and_then(|raw| bind_io(raw, bind_personality));
        if first.is_err() {
            failed.store(true, Ordering::Release);
            return first;
        }
        // Help drain any remaining CGUs in-process on the parent thread without
        // spawning additional workers or serializing wire packets.
        while !failed.load(Ordering::Acquire) {
            let index = next.fetch_add(1, Ordering::Relaxed);
            if index >= cgu_count {
                break;
            }
            let outcome = files
                .open_backend()
                .and_then(|backend| compile_local(index, backend))
                .and_then(|raw| bind_io(raw, bind_personality));
            if outcome.is_err() {
                failed.store(true, Ordering::Release);
            }
            if let Ok(mut slot) = slots[index - 1].lock() {
                *slot = Some(outcome);
            }
        }
        first
    });
    drop(lease);

    let mut objects = Vec::with_capacity(cgu_count);
    objects.push(first_result?);
    for slot in slots {
        let outcome = slot
            .into_inner()
            .map_err(|_| io::Error::other("CGU worker slot poisoned"))?
            .ok_or_else(|| io::Error::other("CGU compilation aborted after sibling failure"))?;
        objects.push(outcome?);
    }
    Ok(objects)
}

/// Entry point for `--rustgm-compile-cgu <level>:<bind_personality>`.
pub(super) fn worker(spec: &OsStr, files: &dyn SourceFiles) -> Result<(), Error> {
    let spec = spec
        .to_str()
        .ok_or_else(|| Error::usage("invalid CGU worker specification"))?;
    let (level_str, bind_str) = spec
        .split_once(':')
        .ok_or_else(|| Error::usage("malformed CGU worker specification"))?;
    let level = level_str
        .parse::<u32>()
        .map_err(|_| Error::usage("invalid CGU worker optimization level"))?;
    let bind_personality = match bind_str {
        "0" => false,
        "1" => true,
        _ => return Err(Error::usage("invalid CGU worker personality flag")),
    };
    let mut packet = Vec::new();
    io::stdin()
        .lock()
        .read_to_end(&mut packet)
        .map_err(|error| Error::io("reading CGU packet", &error))?;
    let backend = files
        .open_backend()
        .map_err(|error| Error::Compile(Failure::Write("object", error)))?;
    let raw = names::ObjectWriter::compile_cgu_packet(
        &packet,
        backend,
        level,
        crate::backend::SectionLayout::PerSymbol,
    )
    .map_err(|error| Error::Compile(Failure::Write("object", error)))?;
    let bound = super::bind_object_bytes(raw, bind_personality)?;
    io::stdout()
        .lock()
        .write_all(&bound)
        .map_err(|error| Error::io("writing CGU object", &error))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_count_defaults_to_direct_and_ignores_cpus() {
        assert_eq!(resolve_count(None, 0), 1);
        assert_eq!(resolve_count(None, 3), 1);
        assert_eq!(resolve_count(Some(16), 0), 1);
        assert_eq!(resolve_count(Some(0), 3), 1);
        assert_eq!(resolve_count(Some(1), 3), 1);
        assert_eq!(resolve_count(Some(4), 3), 4);
        assert_eq!(resolve_count(Some(16), 3), 16);
    }

    #[test]
    fn parse_makeflags_handles_pipes_fifos_disabled_and_jobs() {
        assert_eq!(
            parse_makeflags("-j --jobserver-fds=3,4 --jobserver-auth=3,4"),
            JobserverConfig::Pipe {
                read_fd: 3,
                write_fd: 4
            }
        );
        assert_eq!(
            parse_makeflags("--jobserver-auth=fifo:/tmp/cargo-jobserver"),
            JobserverConfig::Fifo(PathBuf::from("/tmp/cargo-jobserver"))
        );
        assert_eq!(
            parse_makeflags("-j --jobserver-auth=-2,-2"),
            JobserverConfig::Disabled
        );
        assert_eq!(
            parse_makeflags("-j1"),
            JobserverConfig::None {
                explicit_jobs: Some(1)
            }
        );
        assert_eq!(
            parse_makeflags("-j 4"),
            JobserverConfig::None {
                explicit_jobs: Some(4)
            }
        );
        assert_eq!(
            parse_makeflags("--jobserver-auth=3,4 --jobserver-auth=5,6"),
            JobserverConfig::Pipe {
                read_fd: 5,
                write_fd: 6
            }
        );
    }
}
