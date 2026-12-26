use std::borrow::Cow;
use std::ops::Deref;

fn reordered<A, B>(a: A, b: B, x: &u8) -> (u32, &u8)
where
    B: for<'a> Fn(&'a u8) -> &'a u8,
    A: Copy + Fn(u32) -> u32,
{
    (a(7), b(x))
}

fn twice<F>(f: F, x: &u8, y: &u8) -> u8
where
    F: for<'a> Fn(&'a u8) -> &'a u8,
{
    *f(x) + *f(y)
}

struct Wrap<F>(F);
impl<F: for<'a> Fn(&'a u8) -> &'a u8> Wrap<F> {
    fn new(f: F) -> Self { Wrap(f) }
    fn run<G: Fn(u32) -> u32>(&self, x: &u8, g: G) -> (u8, u32) {
        (*(self.0)(x), g(5))
    }
}

trait MyFn: for<'a> Fn(&'a u8) -> &'a u8 {}
impl<T: for<'a> Fn(&'a u8) -> &'a u8> MyFn for T {}
fn use_super<F: MyFn>(f: F, x: &u8) -> &u8 { f(x) }

fn apply<F: for<'a> Fn(&'a i32) -> &'a i32>(f: F, x: &i32) -> &i32 { f(x) }
fn nested_test(v: &i32) -> &i32 {
    apply(|x| {
        let inner = |y: &i32| *y + 1;
        let _ = inner(x);
        apply(|z| z, x)
    }, v)
}

trait Yokeable<'a> {
    type Output;
}
impl<'a> Yokeable<'a> for Cow<'static, str> {
    type Output = Cow<'a, str>;
}

struct Yoke<Y, C>(std::marker::PhantomData<(Y, C)>, usize);
impl<Y: for<'a> Yokeable<'a>, C: Deref> Yoke<Y, C> {
    fn attach<F>(cart: C, f: F) -> Self
    where
        F: for<'de> FnOnce(&'de <C as Deref>::Target) -> <Y as Yokeable<'de>>::Output,
    {
        let _ = f(cart.deref());
        Yoke(std::marker::PhantomData, 1)
    }
}

fn make_cow(cart: Box<str>) -> Yoke<Cow<'static, str>, std::rc::Rc<Box<str>>> {
    Yoke::attach(std::rc::Rc::new(cart), |s| Cow::Borrowed(&**s))
}

#[cfg(escape_input)]
fn bad_escape<'x>(x: &'x i32) {
    let v = 0i32;
    let _ = apply(|_y| x, &v);
}

#[cfg(leak_placeholder)]
fn bad_leak<'x>(slot: &mut &'x i32) {
    fn pass<F: for<'a> FnMut(&'a i32)>(mut f: F) {
        let v = 0i32;
        f(&v);
    }
    pass(|y| { *slot = y; });
}

#[cfg(escape_cow)]
fn bad_cow<'x>(cart: Box<str>, ext: &'x str) -> Yoke<Cow<'static, str>, std::rc::Rc<Box<str>>> {
    Yoke::attach(std::rc::Rc::new(cart), |_s| Cow::Borrowed(ext))
}

fn main() {
    let v = 10u8;
    let (n, r) = reordered(|k| k + 1, |p| p, &v);
    let w = Wrap::new(|p| p);
    let (a, b) = w.run(&4, |k| k * 2);
    let y = make_cow("hi".into());
    println!("{} {} {} {} {} {} {} {}", n, *r, twice(|p| p, &1, &2), a, b, *use_super(|p| p, &6), *nested_test(&42), y.1);
}
