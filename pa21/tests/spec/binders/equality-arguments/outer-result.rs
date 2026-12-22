trait Read<'a> {
    type Item;
}
fn check<F, X>(_: &F)
where
    F: for<'a> Read<'a, Item = X>,
{
}

fn borrow<'b, F>(f: &F, _: &'b u8)
where
    F: for<'a> Read<'a, Item = &'b u8>,
{
    check(f)
}

fn main() {}
