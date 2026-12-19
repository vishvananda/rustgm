struct Range<const MIN: i32>;
struct Date(i32);
impl Date {
    const MIN: Self = Self::new(1);
    const fn new(day: i32) -> Self {
        Self(day)
    }
    const fn day(self) -> i32 {
        self.0
    }
}
type Days = Range<{ Date::MIN.day() }>;
fn main() {
    let _: Days = Range::<2>;
}
