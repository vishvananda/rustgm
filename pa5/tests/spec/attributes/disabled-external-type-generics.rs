unsafe extern "C" {
    #[cfg(false)]
    type Hooks<'a>;
    #[cfg(false)]
    type Session<'a, T>;
    #[cfg(false)]
    type Bounded<'a>: Send
    where
        Self: 'a;
    #[cfg(false)]
    type Defined<T> = T;
}
#[cfg(false)]
unsafe extern "C" {
    type Opaque<'a>;
}
fn main() {}
