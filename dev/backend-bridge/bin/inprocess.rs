//! Same driver and object adapter as the reference binary.
fn main() -> std::process::ExitCode {
    rustgm::run(std::env::args_os().skip(1), rustgm_backend_bridge::open)
}
