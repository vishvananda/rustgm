extern crate palette;

fn read(input: palette::Event<u8>) -> u8 {
    match input {
        <palette::Event<u16>>::Missing => 0,
        palette::Event::Value(n) => n,
    }
}

fn main() {
    let _ = 1 / ((read(palette::Event::Missing) == 0) as u8);
    let _ = 1 / ((read(palette::Event::Value(7)) == 7) as u8);
}
