enum Empty {}

const INVALID: &Empty = unsafe { &*(&() as *const () as *const Empty) };

fn main() {}
