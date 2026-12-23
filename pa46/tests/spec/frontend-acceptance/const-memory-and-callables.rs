fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}

trait Sealed {
    type Buf: 'static;
    fn cap(&self) -> usize;
}

trait SizedLen: Sealed {
    const LEN: usize;
}

const fn fib(n: usize) -> usize {
    if n <= 1 { n } else { fib(n - 1) + fib(n - 2) }
}

impl SizedLen for u32 {
    const LEN: usize = fib(6);
}

impl Sealed for u32 {
    type Buf = [u8; Self::LEN];
    fn cap(&self) -> usize {
        Self::LEN
    }
}

const fn trim_mid(slice: &[u32]) -> &[u32] {
    match slice {
        [_, mid @ .., _] => mid,
        _ => &[],
    }
}

static TABLE: [u32; 5] = [10, 20, 30, 40, 50];
const MIDDLE: &[u32] = trim_mid(&TABLE);
const SUM: u32 = MIDDLE[0] + MIDDLE[1] + MIDDLE[2];

struct Tail<T: ?Sized> {
    tag: u8,
    data: T,
}

const TAIL_REF: &Tail<[u8]> = &Tail {
    tag: 7,
    data: [3, 5, 9],
};

fn main() {
    let buf: <u32 as Sealed>::Buf = [1u8; 8];
    let x = 0u32;
    check(x.cap() == 8);
    check(buf[0] == 1 && buf[7] == 1);
    check(SUM == 90);
    check(MIDDLE[1] == 30);
    check(TAIL_REF.tag == 7);
    check(TAIL_REF.data[0] + TAIL_REF.data[2] == 12);
}
