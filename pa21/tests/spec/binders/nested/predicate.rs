trait Read<'a> {}
struct Window<T: for<'a> Read<'a>>(T);
trait Mark {}

fn require<T>()
where
    Window<T>: Mark,
{
}

fn main() {}
