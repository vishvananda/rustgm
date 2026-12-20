use std::cmp::Ordering;

type Direction = Ordering;

macro_rules! classify {
    ($name:ident, $ty:ty, { $($variant:ident => $score:literal),+ $(,)? }) => {
        fn $name(value: Result<Ordering, ()>) -> u8 {
            match value {
                $(Ok(<$ty>::$variant) => $score,)+
                Err(()) => 0,
            }
        }
    };
}

classify!(score, Direction, { Less => 1, Equal => 2, Greater => 3 });

fn main() {
    assert_eq!(score(Ok(2u8.cmp(&3))), 1);
    assert_eq!(score(Ok(2u8.cmp(&2))), 2);
    assert_eq!(score(Ok(3u8.cmp(&2))), 3);
    assert_eq!(score(Err(())), 0);
}
