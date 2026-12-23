trait Source {
    type Item;
}

struct Sensor;
impl Source for Sensor {
    type Item = u16;
}

fn receive<S: Source>(_item: S::Item) {}

fn check() {
    receive::<Sensor>(1);
}

fn main() {}
