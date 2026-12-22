trait Valid {}
trait Boxed<T>
where
    T: Valid,
{
}
trait Store {
    type Item: Valid;
    type Cell<T: Valid>: Boxed<T>;
    type Other<T>: Boxed<Self::Item>;
}

fn main() {}
