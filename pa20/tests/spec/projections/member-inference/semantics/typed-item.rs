trait Source {
    type Item;
}

struct Sensor;
impl Source for Sensor {
    type Item = u16;
}

fn receive<S: Source>(_item: S::Item, _tag: bool) {}

fn check() {
    receive(1u16, true);
}

fn main() {}
