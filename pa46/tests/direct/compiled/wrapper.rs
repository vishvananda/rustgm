mod hidden {
    pub struct Wrapper<T>(pub T);

    impl<T> Wrapper<T> {
        pub fn get(&self) -> &T { &self.0 }
    }

    impl<T> std::ops::Deref for Wrapper<T> {
        type Target = T;

        fn deref(&self) -> &T { &self.0 }
    }
}

pub fn sample() -> hidden::Wrapper<u8> {
    hidden::Wrapper(42)
}
