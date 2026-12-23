struct Forever<T: 'static>(T);

fn check<T>() {
    let make = || -> Forever<T> { loop {} };
    make();
}

fn main() {}
