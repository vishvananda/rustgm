#[derive(Clone)]
struct No;

trait Foo {
    type Out;
}

#[cfg(not(non_copy_string))]
impl Foo for No {
    type Out = u8;
}

#[cfg(non_copy_string)]
impl Foo for No {
    type Out = String;
}

struct W<T: Foo>(T::Out);

impl<T: Foo> Clone for W<T>
where
    T::Out: Clone,
{
    fn clone(&self) -> Self {
        W(self.0.clone())
    }
}

impl<T> Copy for W<T>
where
    T: Foo + Clone,
    T::Out: Copy,
{
}

#[derive(Clone)]
struct A(W<No>);
impl Copy for A {}

#[cfg(uncond_clone)]
mod bad_uncond {
    struct NonCopy(String);
    impl Clone for NonCopy {
        fn clone(&self) -> Self {
            NonCopy(self.0.clone())
        }
    }
    #[derive(Clone)]
    struct Bad(NonCopy);
    impl Copy for Bad {}
}

fn main() {
    #[cfg(not(non_copy_string))]
    {
        let a = A(W(42));
        let b = a;
        let c = a;
        println!("{} {}", b.0.0, c.0.0);
    }
}
