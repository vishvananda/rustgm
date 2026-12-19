struct Range<const MIN: i32>;
struct Date(i32);
impl Date {
    const fn day(self) -> Range<{ Date(1).value() }> {
        Range
    }
    const fn value(self) -> i32 {
        let _ = self.day();
        1
    }
}
fn main() {}
