trait T<'a> {
    type O;
    fn tag(&self) -> u32;
}

trait Y<'a> {
    type Out;
}

struct Good;
impl<'a> T<'a> for Good {
    type O = (&'a (), &'static u32);
    fn tag(&self) -> u32 { 11 }
}

struct YokeSrc;
impl<'a> Y<'a> for YokeSrc {
    type Out = u8;
}

struct YokeUse<'b>(&'b u8);
impl<'a, 'b> T<'a> for YokeUse<'b> {
    type O = &'b <YokeSrc as Y<'a>>::Out;
    fn tag(&self) -> u32 { *self.0 as u32 }
}

fn check_static<X, U: 'static>(x: &X) -> u32
where
    for<'a> X: T<'a, O = (&'a (), &'static U)>,
{
    x.tag()
}

fn check_yoke<'b, X, Z>(x: &X) -> u32
where
    for<'a> Z: Y<'a>,
    for<'a> X: T<'a, O = &'b <Z as Y<'a>>::Out>,
{
    x.tag()
}

#[cfg(missing_static)]
fn bad_static<X, U>()
where
    for<'a> X: T<'a, O = (&'a (), &'static U)>,
{
}

#[cfg(mixed_missing_static)]
fn bad_mixed<'b, X, Z, U>()
where
    for<'a> Z: Y<'a>,
    for<'a> X: T<'a, O = (&'b <Z as Y<'a>>::Out, &'static U)>,
{
}

fn main() {
    let b = 22u8;
    let y = YokeUse(&b);
    println!("{} {}", check_static::<Good, u32>(&Good), check_yoke::<_, YokeSrc>(&y));
}
