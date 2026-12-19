// The result borrows the input, which is dropped before the result is read.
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
fn first(signature: Input) -> &u8 {
    match signature.read_all(Unspecified, |input| match input.read_rest() {
        Res::Ok(rest) => {
            let first: &u8 = rest.conv();
            Res::Ok(first)
        }
        Res::Err(error) => Res::Err(error),
    }) {
        Res::Ok(first) => first,
        Res::Err(_) => &0,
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
    let kept;
    {
        let bytes = [4u8, 3];
        kept = first(Input { bytes: &bytes });
    }
    check(*kept == 4);
}
