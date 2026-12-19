// digest's `DynDigest::finalize_into` writes `buf.try_into().map_err(..)
// .map(|buf| FixedOutput::finalize_into(self, buf))`. Only the closure's
// call settles `try_into`'s target, so the closure's input is the caller's
// open type until its body makes it `&mut Output<D>`. The input's lifetime
// is then the caller's, as the reborrow of `buf` that the impl requires.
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

impl<T, E> Res<T, E> {
    fn map_err<G, O: FnOnce(E) -> G>(self, op: O) -> Res<T, G> {
        match self {
            Res::Ok(value) => Res::Ok(value),
            Res::Err(error) => Res::Err(op(error)),
        }
    }
}

struct Cell<N>(N);

impl<'a, N> TryFromSlice<&'a mut [Cell<N>]> for &'a mut Cell<N> {
    fn try_from_slice(cells: &'a mut [Cell<N>]) -> Res<Self, SliceError> {
        match cells {
            [only] => Res::Ok(only),
            _ => Res::Err(SliceError),
        }
    }
}

trait OutputSizeUser {
    type OutputSize;
}

type Output<D> = Cell<<D as OutputSizeUser>::OutputSize>;

trait FixedOutput: OutputSizeUser + Sized {
    fn finalize_into(self, out: &mut Output<Self>);
}

struct InvalidBufferSize;

trait DynDigest: OutputSizeUser {
    fn finalize_into(self, buf: &mut [Output<Self>]) -> Res<(), InvalidBufferSize>;
}

impl<D: FixedOutput> DynDigest for D {
    fn finalize_into(self, buf: &mut [Output<Self>]) -> Res<(), InvalidBufferSize> {
        buf.try_into_slice()
            .map_err(|_| InvalidBufferSize)
            .map(|buf| FixedOutput::finalize_into(self, buf))
    }
}

struct Counter(u8);

impl OutputSizeUser for Counter {
    type OutputSize = u8;
}

impl FixedOutput for Counter {
    fn finalize_into(self, out: &mut Cell<u8>) {
        out.0 = self.0;
    }
}

fn main() {
    let mut one = [Cell(0u8)];
    match DynDigest::finalize_into(Counter(7), &mut one) {
        Res::Ok(()) => check(one[0].0 == 7),
        Res::Err(InvalidBufferSize) => check(false),
    }
    let mut two = [Cell(0u8), Cell(0u8)];
    match DynDigest::finalize_into(Counter(8), &mut two) {
        Res::Ok(()) => check(false),
        Res::Err(InvalidBufferSize) => check(two[0].0 == 0),
    }
}
