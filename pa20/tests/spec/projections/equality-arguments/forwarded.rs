fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
trait Measure {
    type Unit;
    fn measure(&self) -> Self::Unit;
}
trait Total {
    fn total(&self) -> u32;
}
impl Total for u8 {
    fn total(&self) -> u32 {
        *self as u32
    }
}
struct Meter(u8);
impl Measure for Meter {
    type Unit = u8;
    fn measure(&self) -> u8 {
        self.0
    }
}
struct Log {
    sum: u32,
}
// `U` occurs only in the equality. The call's result is already known, so
// the caller's premise `M: Measure<Unit = U>` is what determines it.
fn record<M, U>(value: &M, log: &mut Log) -> u32
where
    M: Measure<Unit = U>,
    U: Total,
{
    log.sum += value.measure().total();
    log.sum
}
fn forward<M, U>(value: &M, log: &mut Log) -> u32
where
    M: Measure<Unit = U>,
    U: Total,
{
    record(value, log)
}
fn main() {
    let mut log = Log { sum: 0 };
    check(forward(&Meter(4), &mut log) == 4);
    check(forward(&Meter(9), &mut log) == 13);
    check(record(&Meter(1), &mut log) == 14);
}
