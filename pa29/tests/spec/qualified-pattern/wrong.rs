extern crate palette;

enum Shade {
    Left,
    Right,
}

enum Pick {
    None,
    Some(palette::Shade),
}

macro_rules! lookup {
    ($name:ident, $ty:ty, { $($variant:ident => $index:literal),+ $(,)? }) => {
        fn $name(value: Pick) -> u8 {
            match value {
                $(Pick::Some(<$ty>::$variant) => $index,)+
                _ => 0,
            }
        }
    };
}

lookup!(index, Shade, { Left => 1, Right => 2 });

fn main() {
    let _ = 1 / ((index(Pick::Some(palette::Shade::Left)) == 1) as u8);
    let _ = 1 / ((index(Pick::Some(palette::Shade::Right)) == 2) as u8);
    let _ = 1 / ((index(Pick::None) == 0) as u8);
}
