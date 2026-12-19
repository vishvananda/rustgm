// A closure result whose lifetime the body learns only through the impl it
// selects, as ring's `read_all` closures convert slices with `try_into`.
// `impl<'a> Conv<&'a u8> for &'a [u8]` ties the result to the input.
#[derive(Clone, Copy)]
struct Input<'a> {
    bytes: &'a [u8],
}
struct Reader<'a> {
    input: Input<'a>,
    read: bool,
}
enum Res<T, E> {
    Ok(T),
    Err(E),
}
#[derive(Clone, Copy)]
struct Unspecified;
trait Conv<T> {
    fn conv(self) -> T;
}
impl<'a> Conv<&'a u8> for &'a [u8] {
    fn conv(self) -> &'a u8 {
        &self[0]
    }
}
impl<'a> Conv<Input<'a>> for &'a [u8] {
    fn conv(self) -> Input<'a> {
        Input { bytes: self }
    }
}
impl<'a> Input<'a> {
    fn read_all<F, R, E>(&self, incomplete: E, read: F) -> Res<R, E>
    where
        F: FnOnce(&mut Reader<'a>) -> Res<R, E>,
    {
        let mut reader = Reader {
            input: *self,
            read: false,
        };
        match read(&mut reader) {
            Res::Ok(value) => {
                if reader.read {
                    Res::Ok(value)
                } else {
                    Res::Err(incomplete)
                }
            }
            Res::Err(error) => Res::Err(error),
        }
    }
}
impl<'a> Reader<'a> {
    fn read_rest(&mut self) -> Res<&'a [u8], Unspecified> {
        if self.read {
            Res::Err(Unspecified)
        } else {
            self.read = true;
            Res::Ok(self.input.bytes)
        }
    }
}
// Annotated locals, as ring writes `let signature_r: &[u8; ELEM_LEN] = ...`.
fn annotated(signature: Input) -> u8 {
    let pair = signature.read_all(Unspecified, |input| {
        let rest = match input.read_rest() {
            Res::Ok(rest) => rest,
            Res::Err(error) => return Res::Err(error),
        };
        let first: &u8 = rest.conv();
        let whole: Input = rest.conv();
        Res::Ok((first, whole))
    });
    match pair {
        Res::Ok((first, whole)) => *first + whole.bytes[1],
        Res::Err(_) => 0,
    }
}
// The region written in a path's trait argument.
fn qualified(signature: Input) -> u8 {
    let first = signature.read_all(Unspecified, |input| match input.read_rest() {
        Res::Ok(rest) => Res::Ok(Conv::<&u8>::conv(rest)),
        Res::Err(error) => Res::Err(error),
    });
    match first {
        Res::Ok(first) => *first,
        Res::Err(_) => 0,
    }
}
// The tail converts, and the creator's annotation fixes the result type.
fn tail(signature: Input) -> u8 {
    let first: Res<&u8, Unspecified> =
        signature.read_all(Unspecified, |input| match input.read_rest() {
            Res::Ok(rest) => Res::Ok(rest.conv()),
            Res::Err(error) => Res::Err(error),
        });
    match first {
        Res::Ok(first) => *first,
        Res::Err(_) => 0,
    }
}
// A generic function's bound selects the impl.
fn convert<S: Conv<T>, T>(source: S) -> T {
    source.conv()
}
fn generic(signature: Input) -> u8 {
    let first = signature.read_all(Unspecified, |input| match input.read_rest() {
        Res::Ok(rest) => {
            let first: &u8 = convert(rest);
            Res::Ok(first)
        }
        Res::Err(error) => Res::Err(error),
    });
    match first {
        Res::Ok(first) => *first,
        Res::Err(_) => 0,
    }
}
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
fn main() {
    let bytes = [4u8, 3];
    let input = Input { bytes: &bytes };
    check(annotated(input) == 7);
    check(qualified(input) == 4);
    check(tail(input) == 4);
    check(generic(input) == 4);
}
