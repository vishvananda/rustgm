trait Sample {}
impl Sample for f32 {}
struct Reading<T: Sample> {
    value: T,
}
fn main() {
    let x = Reading::<_> { value: 1.5 };
    if x.value != 1.5 {
        loop {}
    }
}
