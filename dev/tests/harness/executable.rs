//! Check entry selection and reachable instances through the compiler under test.
use std::{
    io::{self, Write},
    process::{Command, Stdio},
};

/// Only a reported source error can satisfy a negative case. Keep process and
/// protocol failures outside the result compared to each declared outcome.
pub fn check(source: &str) -> io::Result<Result<(), String>> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_rustgm"))
        .args(["--emit-lowir", "--cap-lints=allow"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let written = child
        .stdin
        .take()
        .ok_or_else(|| io::Error::other("compiler stdin was not piped"))?
        .write_all(source.as_bytes());
    let output = child.wait_with_output()?;
    written?;
    let diagnostics = String::from_utf8(output.stderr).map_err(io::Error::other)?;
    match output.status.code() {
        Some(0) if !output.stdout.is_empty() && diagnostics.is_empty() => Ok(Ok(())),
        Some(1) if output.stdout.is_empty() && diagnostics.starts_with("ERROR: ") => {
            Ok(Err(diagnostics))
        }
        _ => Err(io::Error::other(format!(
            "invalid compiler result ({}), {} output bytes, {diagnostics}",
            output.status,
            output.stdout.len()
        ))),
    }
}
