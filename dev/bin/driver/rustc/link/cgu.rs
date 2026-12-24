//! Parallel multi-CGU backend compilation using isolated worker subprocesses.
//!
//! The pinned `liburc_c_api.so` serializes `cppgm_lowir_compile_with_flags`
//! behind an internal process-global mutex (`BACKEND_MUTEX`). Running CGU 0
//! in-process while spawning bounded worker invocations of the current
//! executable (`--rustgm-compile-cgu`) achieves full multi-core parallelism
//! over the fast binary C ABI with zero text-LowIR serialization and zero
//! `unsafe` code.
use std::ffi::OsStr;
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::super::Error;
use super::personality;
use crate::driver::{Failure, SourceFiles};
use crate::names;

/// Cap concurrent CGU workers per compiler invocation so parallel Cargo builds
/// (`-j`) never oversubscribe the host or exhaust task limits.
const MAX_WORKERS: usize = 8;

/// Resolve `(requested_cgus, explicit)` for one compilation unit.
pub(super) fn resolve_count(requested: Option<usize>, level: u32) -> (usize, bool) {
    if let Some(count) = requested {
        return (count, true);
    }
    if level == 0 {
        return (1, false);
    }
    let cpus = std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .min(MAX_WORKERS);
    (cpus, false)
}

/// Apply in-memory unwind personality binding (or objcopy fallback if layout
/// is non-standard) to a compiled ELF relocatable object.
pub(super) fn bind_object(bytes: Vec<u8>, bind_personality: bool) -> Result<Vec<u8>, Error> {
    if !bind_personality {
        return Ok(bytes);
    }
    if let Some(native) = personality::Object::bind(&bytes) {
        let mut out = Vec::with_capacity(bytes.len());
        native
            .write(&mut out)
            .map_err(|error| Error::io("binding unwind personality", &error))?;
        return Ok(out);
    }
    bind_via_objcopy(&bytes)
}

fn bind_via_objcopy(bytes: &[u8]) -> Result<Vec<u8>, Error> {
    use personality::{CPP, RUST, cell};
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp: PathBuf =
        std::env::temp_dir().join(format!("rustgm-cgu-bind-{}-{unique}.o", std::process::id()));
    std::fs::write(&temp, bytes)
        .map_err(|error| Error::io(format_args!("writing {}", temp.display()), &error))?;
    let mut command = Command::new("objcopy");
    command
        .args([
            "--redefine-sym".into(),
            format!("{CPP}={RUST}"),
            "--redefine-sym".into(),
            format!("{}={}", cell(CPP), cell(RUST)),
        ])
        .arg(&temp);
    let run_result = super::run(command, "binding the unwind personality");
    let read_result = run_result.and_then(|()| {
        std::fs::read(&temp)
            .map_err(|error| Error::io(format_args!("reading {}", temp.display()), &error))
    });
    let _ = std::fs::remove_file(&temp);
    read_result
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

fn run_worker_once(exe: &PathBuf, spec: &str, packet: &[u8]) -> io::Result<Vec<u8>> {
    let child = Command::new(exe)
        .arg("--rustgm-compile-cgu")
        .arg(spec)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut guard = ChildGuard(Some(child));
    if let Some(mut stdin) = guard.0.as_mut().and_then(|c| c.stdin.take()) {
        // The worker reads stdin completely to EOF before writing anything to
        // stdout, so writing synchronously and closing stdin cannot deadlock.
        stdin.write_all(packet)?;
        drop(stdin);
    }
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

/// Compile CGU 0 via `compile_local` on the current thread while compiling
/// `remote_packets` (`1..N`) concurrently in bounded worker subprocesses.
/// Returns all `N` personality-bound ELF objects in deterministic order `0..N`.
pub(super) fn compile_parallel(
    remote_packets: &[Vec<u8>],
    compile_local: &mut dyn FnMut() -> io::Result<Vec<u8>>,
    level: u32,
    bind_personality: bool,
) -> io::Result<Vec<Vec<u8>>> {
    let exe = std::env::current_exe()?;
    let spec = format!("{level}:{}", u8::from(bind_personality));
    let cpus = std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .min(MAX_WORKERS);
    let pool = remote_packets.len().min(cpus.saturating_sub(1).max(1));
    let next = AtomicUsize::new(0);
    let slots: Vec<Mutex<Option<io::Result<Vec<u8>>>>> = (0..remote_packets.len())
        .map(|_| Mutex::new(None))
        .collect();

    let first_result: io::Result<Vec<u8>> = std::thread::scope(|scope| {
        let drain = || loop {
            let index = next.fetch_add(1, Ordering::Relaxed);
            if index >= remote_packets.len() {
                break;
            }
            let outcome = run_worker_once(&exe, &spec, &remote_packets[index]);
            if let Ok(mut slot) = slots[index].lock() {
                *slot = Some(outcome);
            }
        };
        for _ in 0..pool {
            scope.spawn(drain);
        }
        let raw_first = compile_local()?;
        let bound = bind_object(raw_first, bind_personality).map_err(|error| match error {
            Error::Usage(msg) => io::Error::other(msg),
            Error::Compile(_) => io::Error::other("failed binding CGU 0 personality"),
        })?;
        // If explicit `-C codegen-units=N` exceeds `MAX_WORKERS`, help drain
        // remaining packets on this thread after CGU 0 completes.
        drain();
        Ok(bound)
    });

    let mut objects = Vec::with_capacity(remote_packets.len() + 1);
    objects.push(first_result?);
    for slot in slots {
        let outcome = slot
            .into_inner()
            .map_err(|_| io::Error::other("CGU worker slot poisoned"))?
            .ok_or_else(|| io::Error::other("missing CGU worker result"))?;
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
    let bound = bind_object(raw, bind_personality)?;
    io::stdout()
        .lock()
        .write_all(&bound)
        .map_err(|error| Error::io("writing CGU object", &error))
}
