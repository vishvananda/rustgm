// A mutable reference to a field of the same lifetime makes the record invariant.
struct Field<'a, 'b> {
    value: &'a u8,
    destination: &'b mut &'a u8,
}
fn get<'a, 'b>(pair: (u8, Field<'a, 'b>)) -> u8 {
    let (_, mut field) = pair;
    let local = 42u8;
    field.value = &local;
    *field.value
}
fn main() {
    let mut target = &0u8;
    let n = get((
        0,
        Field {
            value: &0,
            destination: &mut target,
        },
    ));
    let _ = 1 / ((n == 42) as u8);
}
