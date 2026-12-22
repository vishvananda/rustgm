use std::ops::Mul;

struct Step(usize);

impl Mul<Step> for usize {
    type Output = usize;

    fn mul(self, step: Step) -> usize {
        self * step.0 + 1
    }
}

fn main() {
    let add = |x, y| x + y;
    let sub = |x| 7u64 - x;
    let shift = |x, n| x << n;
    let eq = |x, y| x == y;
    let bools = |x, y| x & y;
    let offset = |s| 2usize * s;
    let join = |x, y| x + y;
    let mut count = 0u32;
    let mut record = |n| count += n;
    record(3);
    assert_eq!(count, 3);
    println!("{} {} {} {}", add(1u8, 2), sub(&2), shift(3u8, 2i32), eq(3u8, 3));
    println!("{} {} {}", bools(true, false), offset(Step(4)), join(String::from("a"), "b"));
    let b: i64 = - -{ "5".parse().unwrap() };
    let n: i64 = -'value: { break 'value "8".parse().unwrap() };
    assert_eq!((b, n), (5, -8));
}
