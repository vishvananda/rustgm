trait Apply<E> {
    type Output;
    fn apply(self, exp: E) -> Self::Output;
}

struct Expr<T>(T);
struct Arg(u8);

#[cfg(not(wrong))]
impl<'a, T> Apply<Arg> for &'a Expr<T>
where
    &'a T: for<'b> Apply<&'b Arg, Output = T>,
{
    type Output = Expr<T>;
    fn apply(self, exp: Arg) -> Expr<T> {
        Apply::apply(self, &exp)
    }
}

#[cfg(wrong)]
impl<'a, T> Apply<Arg> for &'a Expr<T>
where
    &'a T: Apply<&'a Arg, Output = T>,
{
    type Output = Expr<T>;
    fn apply(self, exp: Arg) -> Expr<T> {
        Apply::apply(self, &exp)
    }
}

impl<'a, 'b, T> Apply<&'b Arg> for &'a Expr<T>
where
    &'a T: Apply<&'b Arg, Output = T>,
{
    type Output = Expr<T>;
    fn apply(self, exp: &'b Arg) -> Expr<T> {
        Expr(Apply::apply(&self.0, exp))
    }
}

impl Apply<&Arg> for &u8 {
    type Output = u8;
    fn apply(self, exp: &Arg) -> u8 {
        *self + exp.0
    }
}

fn direct<'a, T>(data: &'a T, exp: Arg) -> T
where
    &'a T: for<'b> Apply<&'b Arg, Output = T>,
{
    Apply::apply(data, &exp)
}

#[cfg(escape)]
fn escape<'a, T>(data: &'a T, exp: Arg) -> &'a u8
where
    &'a T: for<'b> Apply<&'b Arg, Output = &'b u8>,
{
    Apply::apply(data, &exp)
}

fn main() {
    let value = Expr(2u8);
    let output = Apply::apply(&value, Arg(40));
    assert_eq!(output.0, 42);
    assert_eq!(direct::<u8>(&value.0, Arg(8)), 10);
}
