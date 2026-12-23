trait Sample {}
impl Sample for u8 {}
struct Pixel<T: Sample> {
    value: T,
}

struct Level<T: Sample>(T);
enum Channel<T: Sample> {
    Red(T),
}

fn main() {
    let pixel = Pixel { value: 0xfe };
    let level = Level(55);
    let Channel::Red(red) = Channel::Red(202);
    if pixel.value != 254 || level.0 != 55 || red != 202 {
        loop {}
    }
}
