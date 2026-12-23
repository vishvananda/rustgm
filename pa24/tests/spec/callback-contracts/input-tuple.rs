struct Forever<T: 'static>(T);

fn register<T, F: Fn(&u8, Forever<T>)>(f: F) {}

fn main() {
    register(|_: &u8, _: Forever<u8>| {});
}
