trait Read<'a> {}
impl<'a> Read<'a> for u8 {}
struct Row<T: for<'a> Read<'a>> {
    value: T,
}

struct Record<T: for<'a> Read<'a>>(Row<T>);
fn extract<T: for<'x> Read<'x>>(record: Record<T>) -> T {
    let row: Row<_> = record.0;
    row.value
}

fn main() {
    if extract(Record(Row { value: 7u8 })) != 7 {
        loop {}
    }
}
