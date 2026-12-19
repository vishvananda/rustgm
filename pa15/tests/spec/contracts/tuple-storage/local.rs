// A record moved from a tuple can store a shorter borrow in its own local.
struct Field<'a> {
    value: &'a u8,
}
fn get<'a>(pair: (u8, Field<'a>)) -> u8 {
    let (_, mut field) = pair;
    let local = 42u8;
    field.value = &local;
    *field.value
}
fn main() {
    let n = get((0, Field { value: &0 }));
    let _ = 1 / ((n == 42) as u8);
}
