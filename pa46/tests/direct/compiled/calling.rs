pub extern "efiapi" fn add(a: u8, b: u64) -> u64 { a as u64 + b }
pub extern "win64" fn double(n: u64) -> u64 { add(0, n) * 2 }
pub extern "system" fn inc(n: u64) -> u64 { n + 1 }
