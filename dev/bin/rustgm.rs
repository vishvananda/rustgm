//! The command line supplies the process arguments and the optional CPPGM adapter.
#[path = "../backend-bridge/src/ffi.rs"]
mod ffi;

fn main() -> std::process::ExitCode {
    rustgm::run(std::env::args_os().skip(1), ffi::open)
}
