use std::cell::Cell;
use std::hint::black_box;

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Row(u32, u32, u32);

#[unsafe(no_mangle)]
#[inline(never)]
pub fn read_row(rows: &[Row], at: usize) -> Row {
    rows[at]
}

#[unsafe(no_mangle)]
#[inline(never)]
pub fn read_three(bytes: &[u8; 3]) -> [u8; 3] {
    *bytes
}

struct Clear<'a>(&'a Cell<Row>);

impl Drop for Clear<'_> {
    fn drop(&mut self) {
        self.0.set(Row(0, 0, 0));
    }
}

#[inline(never)]
fn before_clear(row: &Cell<Row>) -> Row {
    let _guard = Clear(row);
    // SAFETY: The cell is live and initialized. Only the guard writes,
    // and it runs after the evaluation of this return expression.
    unsafe { *row.as_ptr() }
}

fn main() {
    let rows = black_box([Row(1, 2, 3), Row(4, 5, 6)]);
    assert_eq!(read_row(&rows, 0), rows[0]);
    let last = read_row(&rows, 1);
    assert_eq!(last, rows[1]);
    let bytes = black_box([[9, 8, 7], [6, 5, 4]]);
    assert_eq!(read_three(&bytes[0]), [9, 8, 7]);
    assert_eq!(read_three(&bytes[1]), [6, 5, 4]);

    let cell = Cell::new(last);
    assert_eq!(before_clear(&cell), last);
    assert_eq!(cell.get(), Row(0, 0, 0));
    println!("compact reads ok");
}
