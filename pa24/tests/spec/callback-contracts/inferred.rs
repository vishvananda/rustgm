struct Forever<T: 'static>(T);

fn register<X, F: Fn(X)>(f: F) {}

fn check<T>() {
    register(|_: Forever<T>| {});
}

fn main() {}
