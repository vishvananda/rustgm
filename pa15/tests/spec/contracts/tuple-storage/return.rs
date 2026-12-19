// Returning the updated record would expose a local reference.
struct Field<'a> {
    value: &'a u8,
}
fn get<'a>(pair: (u8, Field<'a>)) -> Field<'a> {
    let (_, mut field) = pair;
    let local = 42u8;
    field.value = &local;
    field
}
fn main() {
    let n = get((0, Field { value: &0 }));
    let _ = n;
}
