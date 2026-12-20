type Slot = Event<u8>;

enum Event<T> {
    Missing,
    Value(T),
}

fn read(input: Event<u8>) -> u8 {
    match input {
        <Slot>::Missing => 0,
        Event::Value(n) => n,
    }
}

fn main() {
    let _ = 1 / ((read(Event::Missing) == 0) as u8);
    let _ = 1 / ((read(Event::Value(7)) == 7) as u8);
}
