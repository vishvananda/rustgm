//! Check standalone source through the public Rust 2024 type view.
use std::io::Write;
use std::process::{Command, Stdio};

pub(crate) fn check(
    name: &str,
    source: &str,
    accepted: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut child = Command::new(crate::compiler::path())
        .args(["--emit-types", "--edition=2024", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let write = child
        .stdin
        .take()
        .ok_or("missing compiler stdin")?
        .write_all(source.as_bytes());
    let output = child.wait_with_output()?;
    write?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        output.status.code(),
        Some(i32::from(!accepted)),
        "{name}: {stderr}"
    );
    if accepted {
        assert!(!output.stdout.is_empty(), "{name}: missing type view");
    } else {
        assert!(
            output.stdout.is_empty() && stderr.contains("ERROR:"),
            "{name}: {stderr}"
        );
    }
    Ok(())
}
