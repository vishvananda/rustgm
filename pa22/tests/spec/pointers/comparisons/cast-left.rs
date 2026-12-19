// bytes 1.12.1 src/bytes.rs:574: a raw pointer compared with a reference to a static.
struct Table {
    tag: u8,
}
static EVEN: Table = Table { tag: 1 };
static ODD: Table = Table { tag: 2 };
fn is_even(table: &'static Table) -> bool {
    table as *const Table == &EVEN
}
fn check(ok: bool) {
    let _ = 1 / (ok as u8);
}
fn main() {
    check(is_even(&EVEN));
    check(!is_even(&ODD));
    check(EVEN.tag == 1);
}
