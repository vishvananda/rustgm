// The closure's input lifetime is the caller's reborrow of `buf`. The body
// requires it to be `'static`, which the caller cannot prove for its
// parameter (E0521).
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}

enum Res<T, E> {
    Ok(T),
    Err(E),
}

impl<T, E> Res<T, E> {
    fn map<U, F: FnOnce(T) -> U>(self, op: F) -> Res<U, E> {
        match self {
            Res::Ok(value) => Res::Ok(op(value)),
            Res::Err(error) => Res::Err(error),
        }
    }
}

struct SliceError;

trait TryFromSlice<T>: Sized {
    fn try_from_slice(value: T) -> Res<Self, SliceError>;
}

trait TryIntoSlice<T> {
    fn try_into_slice(self) -> Res<T, SliceError>;
}

impl<T, U: TryFromSlice<T>> TryIntoSlice<U> for T {
    fn try_into_slice(self) -> Res<U, SliceError> {
        U::try_from_slice(self)
    }
}

struct Block(u8);

impl<'a> TryFromSlice<&'a mut [Block]> for &'a mut Block {
    fn try_from_slice(blocks: &'a mut [Block]) -> Res<Self, SliceError> {
        match blocks {
            [only] => Res::Ok(only),
            _ => Res::Err(SliceError),
        }
    }
}

fn whole(blocks: &mut [Block; 1]) -> &mut [Block] {
    blocks
}

fn keep(block: &'static mut Block) {
    block.0 = 0;
}

fn clear(buf: &mut [Block]) -> Res<(), SliceError> {
    buf.try_into_slice().map(|block| keep(block))
}

fn main() {
    let mut blocks = [Block(4)];
    let _ = clear(whole(&mut blocks));
}
