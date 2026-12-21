struct Row { #[cfg(any())] value: u8, count: u8 }
fn runtime() -> u8 { 3 }
static ROW: Row = Row { #[cfg(any())] value: runtime(), count: 1 };
fn main() { let n = ROW.count; }
