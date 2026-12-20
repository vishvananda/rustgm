struct Count<'a, const N: u32>(&'a mut u32);

impl<'a, const N: u32> Drop for Count<'a, N> {
    fn drop(&mut self) {
        *self.0 = 10 * *self.0 + N;
    }
}

struct Pair<T>(T, T);

fn consume<T>(_: T) {}

fn dispatch<T, U>(pair: Pair<T>, last: U, early: bool) {
    if early {
        return;
    }
    consume(pair);
    consume(last);
}

fn main() {
    let mut a = 0;
    let mut b = 0;
    let mut c = 0;
    dispatch(
        Pair(Count::<2>(&mut a), Count::<2>(&mut b)),
        Count::<3>(&mut c),
        true,
    );
    dispatch(
        Pair(Count::<2>(&mut b), Count::<2>(&mut c)),
        Count::<3>(&mut a),
        false,
    );
    dispatch(
        Pair(Count::<3>(&mut c), Count::<3>(&mut a)),
        Count::<2>(&mut b),
        false,
    );
    let _ = 1 / ((a == 233 && b == 222 && c == 323) as i32);
}
