// Each array occupies zero bytes. Only the second slice has elements.
pub const EMPTY: &[u32] = unsafe { &*(16 as *const [u32; 0]) };
pub const FIVE: &[()] = unsafe { &*(32 as *const [(); 5]) };
pub const UNIT: &() = unsafe { &*(48 as *const ()) };
