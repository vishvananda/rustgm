struct Record<'a, E>(&'a u8, E);

trait Convert {
    type Mapped;
    fn map(self) -> Self::Mapped;
}
trait Call<T> {
    type Output;
    fn invoke(self, x: T) -> Self::Output;
}

fn invoke<'a, F, E>(f: F, r: &'a u8) -> E::Mapped
where
    E: Convert,
    F: Call<&'a u8, Output = Record<'a, E>>,
{
    f.invoke(r).1.map()
}

fn pass<'a, F, E>(f: F, r: &'a u8) -> E::Mapped
where
    E: Convert,
    F: Call<&'a u8, Output = Record<'a, E>>,
{
    invoke(f, r)
}

struct Extract;
impl<'a> Call<&'a u8> for Extract {
    type Output = Record<'a, u8>;
    fn invoke(self, r: &'a u8) -> Self::Output {
        Record(r, *r)
    }
}
impl Convert for u8 {
    type Mapped = u8;
    fn map(self) -> Self::Mapped {
        self + 1
    }
}

fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}

fn main() {
    check(pass(Extract, &9) == 10);
}
