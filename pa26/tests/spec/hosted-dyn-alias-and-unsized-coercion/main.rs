use std::borrow::Cow;
use std::cell::RefCell;
use std::ffi::CStr;
use std::pin::Pin;
use std::task::Poll;

// 1. Free type alias expansion in dyn-compatibility check (proptest)
type GoodAlias = u32;
trait DynSafeAlias {
    fn value(&self) -> GoodAlias;
}
struct Counter(u32);
impl DynSafeAlias for Counter {
    fn value(&self) -> GoodAlias {
        self.0
    }
}

#[cfg(non_dyn_alias)]
type SelfAlias<T> = Box<T>;
#[cfg(non_dyn_alias)]
trait NotDynSafe {
    fn make(&self) -> SelfAlias<Self>;
}
#[cfg(non_dyn_alias)]
fn reject_non_dyn(_: &dyn NotDynSafe) {}

// 2. &mut dyn and Box<dyn> deref method dispatch (erased-serde)
trait Evaluator {
    fn eval(&self, x: i32) -> i32;
}
struct Adder(i32);
impl Evaluator for Adder {
    fn eval(&self, x: i32) -> i32 {
        self.0 + x
    }
}
fn call_mut_dyn(e: &mut dyn Evaluator) -> i32 {
    e.eval(5)
}
fn call_box_dyn(e: Box<dyn Evaluator>) -> i32 {
    e.eval(7)
}

// 3. Pin::from(Box::new(...)) CoerceUnsized & Pin<&mut dyn> lifetime shortening (tokio-util)
trait Runner {
    fn run(self: Pin<&mut Self>) -> i32;
}
struct Job<'a>(&'a i32);
impl Runner for Job<'_> {
    fn run(self: Pin<&mut Self>) -> i32 {
        *self.0
    }
}
fn run_pinned<'a>(job: Pin<&mut (dyn Runner + 'a)>) -> i32 {
    job.run()
}

// 4. Nested wrapper Box<RefCell<dyn Trait>> unsizing (criterion-0.3)
fn nested_refcell_unsize() -> Box<RefCell<dyn DynSafeAlias>> {
    Box::new(RefCell::new(Counter(19)))
}

// 5. Open callable trait object output & fn(..) Clone + Cow::Owned (rstest / proptest)
fn call_open_dyn_fn() -> i32 {
    let mut f: Box<dyn FnMut(i32) -> Option<Poll<i32>>> =
        Box::new(|x| Some(Poll::Ready(x + 1)));
    match f(10) {
        Some(Poll::Ready(v)) => v,
        _ => 0,
    }
}

fn clone_fn_ptr<F: Clone + Fn(i32) -> i32>(f: F, x: i32) -> i32 {
    let g = f.clone();
    g(x)
}

fn cow_owned_projection() -> usize {
    let c: Cow<'_, str> = Cow::Owned(String::from("ok"));
    c.len()
}

// 6. Opaque hidden type reveal during unsizing (proptest BoxedStrategy)
fn make_opaque_eval(delta: i32) -> impl Evaluator {
    Adder(delta)
}

fn unsize_opaque_eval(delta: i32) -> Box<dyn Evaluator> {
    Box::new(make_opaque_eval(delta))
}

// 7. CStr early unsized tail (rkyv)
fn cstr_len(s: &CStr) -> usize {
    s.to_bytes().len()
}

fn main() {
    let mut a = Adder(3);
    let r1 = call_mut_dyn(&mut a);
    let r2 = call_box_dyn(Box::new(Adder(4)));
    let val = 23;
    let mut boxed_job: Pin<Box<dyn Runner + '_>> = Pin::from(Box::new(Job(&val)));
    let r3 = run_pinned(boxed_job.as_mut());
    let rc = nested_refcell_unsize();
    let r4 = rc.borrow().value();
    let r5 = call_open_dyn_fn();
    let fp: fn(i32) -> i32 = |x| x * 2;
    let r6 = clone_fn_ptr(fp, 6);
    let r7 = cow_owned_projection();
    let r8 = unsize_opaque_eval(9).eval(1);
    let r9 = cstr_len(c"rust");

    println!("{} {} {} {} {} {} {} {} {}", r1, r2, r3, r4, r5, r6, r7, r8, r9);
}
