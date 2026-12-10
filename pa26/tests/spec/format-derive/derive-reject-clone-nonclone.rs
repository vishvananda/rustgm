struct NoClone(u8);

#[derive(Clone)]
struct Bad(NoClone);

fn main() {}
