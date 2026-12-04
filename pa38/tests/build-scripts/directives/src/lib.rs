//! A library configured by its build script's directives and generated files.
include!(concat!(env!("OUT_DIR"), "/values.rs"));

pub const TEXT: &str = include_str!(concat!(env!("OUT_DIR"), "/nested/text.txt"));
pub const TAG: &str = env!("DIRECTIVE_TAG");

#[cfg(directive_mode)]
pub const MODE: &str = "directive mode";
#[cfg(not(directive_mode))]
pub const MODE: &str = "plain";

#[cfg(directive_value = "seven")]
pub const VALUE: u32 = 7;

pub fn summary() -> String {
    format!(
        "{GENERATED} {TEXT:?} {TAG} {MODE} {VALUE} [{}] {}",
        env!("DIRECTIVE_FEATURES"),
        env!("DIRECTIVE_TARGET")
    )
}
