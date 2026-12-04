//! An attribute macro on a statement is unstable in rustc.
fn statement() -> i32 {
    #[probe::stamp(local)]
    let value = 1;
    value
}
