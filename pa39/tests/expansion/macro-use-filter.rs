#[macro_use(Describe)]
extern crate probe;

#[derive(Describe)]
#[describe(whole)]
struct Record;

#[stamp(excluded)]
fn check() {}

fn main() {}
