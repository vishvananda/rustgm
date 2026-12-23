pub const ADD: extern "efiapi" fn(u8, u64) -> u64 = calling::add;
pub const DOUBLE: extern "win64" fn(u64) -> u64 = calling::double;

#[cfg(wrong)]
pub const INC: extern "C" fn(u64) -> u64 = calling::inc;
#[cfg(not(wrong))]
pub const INC: extern "system" fn(u64) -> u64 = calling::inc;
