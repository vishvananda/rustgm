//! Prints the tokens each probe entry received, and runs what they emitted.
#[derive(probe::Describe)]
#[describe(point)]
struct Point<'a, T: Clone + 'a> {
    #[describe(x)]
    x: &'a T,
    #[cfg(any())]
    hidden: u8,
    step: fn(u8) -> u8,
    marker: core::marker::PhantomData<T>,
}

#[derive(Debug, probe::Describe, Clone)]
enum Shape {
    Dot,
    Line(u8, u8),
}

#[probe::stamp(first)]
#[probe::stamp(second)]
fn ordered() -> u8 {
    1 + 2
}

#[probe::replace(a::b => c, -1)]
fn removed() {}

macro_rules! invisible {
    ($e:expr) => {
        #[probe::stamp(group)]
        const GROUPED: u32 = $e * 2;
    };
}
invisible!(1 + 2);

#[probe::nest]
fn outer() -> u8 {
    7
}

fn main() {
    let value = 4u8;
    let point = Point { x: &value, step: |n| n + 1, marker: core::marker::PhantomData };
    println!("{}", DESCRIBE_POINT);
    println!("{}", DESCRIBE_SHAPE);
    println!("{}", STAMP_FIRST);
    println!("{}", STAMP_SECOND);
    println!("{}", REPLACED_REMOVED);
    println!("{}", STAMP_GROUP);
    println!("{}", DESCRIBE_INNER);
    println!("{} {} {} {:?}", ordered(), GROUPED, outer() + (point.step)(*point.x), Shape::Line(1, 2).clone());
    let _ = Shape::Dot;
}
