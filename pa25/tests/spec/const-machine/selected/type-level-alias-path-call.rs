struct Range<const MIN: i32>;
impl<const MIN: i32> Range<MIN> {
    fn min(&self) -> i32 {
        MIN
    }
}

struct Ranged<const MIN: i32, const MAX: i32>(i32);

impl<const MIN: i32, const MAX: i32> Ranged<MIN, MAX> {
    const fn new_static<const VALUE: i32>() -> Self {
        Self(VALUE)
    }

    const fn shifted<const BY: i32>(self) -> Self {
        Self(self.0 + BY)
    }

    const fn get(self) -> i32 {
        self.0
    }

    const fn span(&self) -> i32 {
        MAX - MIN
    }
}

type Whole = Ranged<-5, 5>;
type Upper<const N: i32> = Ranged<N, 9>;

struct Offset(Whole);

impl Offset {
    const UTC: Self = Self::from_whole(Whole::new_static::<0>());
    const LATER: Self = Self::from_whole(Whole::shifted::<2>(Whole::new_static::<1>()));

    const fn from_whole(whole: Whole) -> Self {
        Self(whole)
    }

    const fn seconds(self) -> i32 {
        self.0.get()
    }
}

type Zero = Range<{ Offset::UTC.seconds() }>;
type Three = Range<{ Offset::LATER.seconds() }>;
type Direct = Range<{ Whole::new_static::<4>().get() }>;
type Span = Range<{ Upper::<3>::new_static::<0>().span() }>;

const FIVE: i32 = Whole::new_static::<5>().get();

fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(divisor: u8) -> u8 {
    1 / divisor
}

fn main() {
    let zero: Zero = Range::<0>;
    check(zero.min() == 0);
    let three: Three = Range::<3>;
    check(three.min() == 3);
    let direct: Direct = Range::<4>;
    check(direct.min() == 4);
    let span: Span = Range::<6>;
    check(span.min() == 6);
    check(FIVE == 5);
}
