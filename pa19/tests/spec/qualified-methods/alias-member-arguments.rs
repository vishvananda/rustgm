trait Zero {
    fn zero() -> Self;
}

impl Zero for u32 {
    fn zero() -> Self {
        0
    }
}

impl Zero for i64 {
    fn zero() -> Self {
        0
    }
}

struct Ranged<const MIN: i32, const MAX: i32>(i32);

impl<const MIN: i32, const MAX: i32> Ranged<MIN, MAX> {
    fn new_static<const VALUE: i32>() -> Self {
        Self(VALUE)
    }

    fn shifted<const BY: i32>(self) -> Self {
        Self(self.0 + BY)
    }

    fn get(self) -> i32 {
        self.0 + MIN * 0 + MAX * 0
    }

    fn bounds(&self) -> (i32, i32) {
        (MIN, MAX)
    }
}

struct Pair<A, B>(A, B);

impl<A: Copy, B: Copy> Pair<A, B> {
    fn make<C: Zero>(a: A, b: B) -> (Self, C) {
        (Pair(a, b), C::zero())
    }

    fn swap<C>(self, extra: C) -> (B, A, C) {
        (self.1, self.0, extra)
    }
}

struct Defaulted<T = u8>(T);

impl<T: Copy> Defaulted<T> {
    fn wrap<U: Zero>(value: T) -> (Self, U) {
        (Defaulted(value), U::zero())
    }

    fn get(&self) -> T {
        self.0
    }
}

type Whole = Ranged<-5, 5>;
type Upper<const N: i32> = Ranged<N, 9>;
type Bytes = Pair<u8, u16>;
type Left<B> = Pair<u8, B>;
type Plain = Defaulted;
type Wide = Defaulted<u32>;

fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(divisor: u8) -> u8 {
    1 / divisor
}

fn main() {
    // An alias that fixes every argument: the turbofish is the function's.
    let whole = Whole::new_static::<2>();
    check(whole.bounds() == (-5, 5));
    // The same through a method called as a path.
    check(Whole::shifted::<3>(whole).get() == 5);
    check(Whole::get(Whole::new_static::<4>()) == 4);
    // An alias with its own parameter, written or inferred.
    let upper = Upper::<3>::new_static::<4>();
    check(upper.bounds() == (3, 9));
    let inferred: Ranged<6, 9> = Upper::new_static::<7>();
    check(inferred.shifted::<1>().get() == 8);
    // Type parameters on the function and on the alias.
    let (pair, zero) = Bytes::make::<u32>(1, 2);
    let _: u32 = zero;
    let (b, a, c) = Bytes::swap::<char>(pair, 'x');
    check(b == 2 && a == 1 && c == 'x');
    let (left, zero) = Left::<u16>::make::<i64>(3, 4);
    let _: i64 = zero;
    check(left.swap::<bool>(true).0 == 4);
    let (left, _) = Left::make::<u32>(5, 6u16);
    check(left.0 == 5);
    // An alias to a type with a default fixes the default.
    let (plain, _) = Plain::wrap::<i64>(7);
    let _: Defaulted<u8> = Defaulted(plain.get());
    check(plain.get() == 7);
    let (wide, _) = Wide::wrap::<u32>(70_000);
    check(wide.get() == 70_000);
    let (direct, _) = Defaulted::wrap::<i64>(9u16);
    let _: Defaulted<u16> = direct;
}
