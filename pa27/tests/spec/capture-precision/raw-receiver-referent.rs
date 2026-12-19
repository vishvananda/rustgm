// The receiver is reached through the `&'b mut Cell` stored in the pointee,
// so its automatic borrow lasts at most `'b`. Returning it for `'a` needs
// `'b: 'a`, which this signature does not state.
struct Cell {
    value: u8,
}

impl Cell {
    fn slot(&mut self) -> &mut u8 {
        &mut self.value
    }
}

struct Wrap<'b>(&'b mut Cell);

fn apply<T, U, F: FnMut(T) -> U>(input: T, mut f: F) -> U {
    f(input)
}

fn through<'a, 'b>(pointer: *mut Wrap<'b>) -> &'a mut u8 {
    let value = apply(pointer, |p| unsafe { (*p).0.slot() });
    value
}

fn main() {
    let mut inner = Cell { value: 5 };
    let mut wrap = Wrap(&mut inner);
    *through(&mut wrap) += 1;
}
