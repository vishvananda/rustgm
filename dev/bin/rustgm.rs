mod bringup;
mod budget_options;
mod census;
mod crates;
mod driver;
mod emission;
mod export_census;
mod link_manifest;
mod modules;
mod procedural;

fn main() -> std::process::ExitCode {
    driver::run(std::env::args().skip(1))
}
