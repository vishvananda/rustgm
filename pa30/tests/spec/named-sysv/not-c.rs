extern "sysv64" fn named() {}

fn main() {
    let _: extern "C" fn() = named;
}
