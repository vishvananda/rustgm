mod model {
    pub enum Side {
        Left,
        Right,
    }
}

enum Other {
    Left,
    Right,
}

enum Pick {
    None,
    Some(model::Side),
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

lookup!(index, Other, { Left => 1, Right => 2 });

fn main() {
    let _ = 1 / ((index(Pick::Some(model::Side::Left)) == 1) as u8);
    let _ = 1 / ((index(Pick::Some(model::Side::Right)) == 2) as u8);
    let _ = 1 / ((index(Pick::None) == 0) as u8);
}
