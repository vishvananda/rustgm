// A method call through a raw-pointer dereference borrows its receiver
// automatically. Nothing bounds that borrow, so the closure's result can take
// the lifetime its caller needs, as with an explicit `&mut *p`. A reference
// stored in the pointee still bounds a receiver reached through it.
struct Cell {
    value: u8,
}

impl Cell {
    fn slot(&mut self) -> &mut u8 {
        &mut self.value
    }

    fn get(&self) -> &u8 {
        &self.value
    }
}

struct Holder {
    tag: u8,
    cell: Cell,
}

struct Wrap<'b>(&'b mut Cell);

fn apply<T, U, F: FnMut(T) -> U>(input: T, mut f: F) -> U {
    f(input)
}

fn slot<'a>(pointer: *mut Cell) -> &'a mut u8 {
    let value = apply(pointer, |p| unsafe { (*p).slot() });
    value
}

fn get<'a>(pointer: *const Cell) -> &'a u8 {
    let value = apply(pointer, |p| unsafe { (*p).get() });
    value
}

fn field<'a>(pointer: *mut Holder) -> &'a mut u8 {
    let value = apply(pointer, |p| unsafe { (*p).cell.slot() });
    value
}

fn through<'a, 'b: 'a>(pointer: *mut Wrap<'b>) -> &'a mut u8 {
    let value = apply(pointer, |p| unsafe { (*p).0.slot() });
    value
}

fn main() {
    let mut cell = Cell { value: 1 };
    *slot(&mut cell) += 1;
    check(*get(&cell) == 2);
    let mut holder = Holder { tag: 9, cell: Cell { value: 3 } };
    *field(&mut holder) += 4;
    check(holder.cell.value == 7 && holder.tag == 9);
    let mut inner = Cell { value: 5 };
    let mut wrap = Wrap(&mut inner);
    *through(&mut wrap) += 1;
    check(inner.value == 6);
}
