extern "sysv64-unwind" fn named() {}

fn main() {
    let _: extern "C-unwind" fn() = named;
}
