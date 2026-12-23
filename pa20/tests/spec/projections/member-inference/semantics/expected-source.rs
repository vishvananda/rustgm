trait Source {
    type Item;
}

struct Sensor;
impl Source for Sensor {
    type Item = u16;
}

fn receive<S: Source>(_item: S::Item) -> S {
    loop {}
}

fn check() {
    let _: Sensor = receive(1);
}

fn main() {}
