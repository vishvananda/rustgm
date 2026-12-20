fn digit<const N: u32>(n: u32) -> u32 {
    10 * n + N
}

struct Count<'a>(&'a mut u32);
impl<'a> Drop for Count<'a> {
    fn drop(&mut self) {
        *self.0 += 1;
    }
}

fn stamp<T, const N: u32>(n: u32, _ticket: T) -> u32 {
    digit::<N>(digit::<7>(digit::<7>(n)))
}

fn plain(n: u32) -> u32 {
    stamp::<u8, 1>(n, 0)
}

fn tracked(n: u32, drops: &mut u32) -> u32 {
    stamp::<Count<'_>, 2>(n, Count(drops))
}

fn main() {
    let mut drops = 0;
    let n = tracked(plain(0), &mut drops);
    let n = tracked(n, &mut drops);
    let _ = 1 / ((n == 771772772 && drops == 2) as i32);
}
