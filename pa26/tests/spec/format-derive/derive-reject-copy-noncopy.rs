struct NoCopy(u8);

#[derive(Copy, Clone)]
struct Bad(NoCopy);

fn main() {}
