extern "system" fn start() {}
fn main() {
    let _: extern "C" fn() = start;
}
