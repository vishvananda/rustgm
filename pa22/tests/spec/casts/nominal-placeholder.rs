struct Cell<T>(T);
fn main() {
    let cell = Cell(7u8);
    let ptr = &cell as *const Cell<u8> as *const Cell<_>;
    let _ = ptr;
}
