//! A script that panics: the unit fails, whatever the panic strategy.
fn main() {
    let input = std::env::var("PANICS_INPUT").unwrap_or_default();
    assert!(!input.is_empty(), "panics: PANICS_INPUT is not declared");
}
