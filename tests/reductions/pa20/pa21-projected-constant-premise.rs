trait Base {
    type Family;
}

trait Ast {
    type Parent: Base;
}

impl<T: Ast> Base for T {
    type Family = <T::Parent as Base>::Family;
}

trait Kind<F> {
    const N: u32;
}

struct Node<T>(T);

impl<T: Ast> Node<T>
where
    Self: Kind<<T::Parent as Base>::Family>,
{
    #[cfg(not(wrong_family))]
    const X: u32 = <Self as Kind<<T::Parent as Base>::Family>>::N;
    #[cfg(wrong_family)]
    const X: u32 = <Self as Kind<u32>>::N;
}

fn main() {}
