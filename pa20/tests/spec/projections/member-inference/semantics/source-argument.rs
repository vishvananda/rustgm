trait Source {
    type Item;
}

struct Sensor;
impl Source for Sensor {
    type Item = u16;
}

fn receive<S: Source>(_item: S::Item, _source: &S) {}

fn check() {
    receive(1, &Sensor);
}

fn main() {}
