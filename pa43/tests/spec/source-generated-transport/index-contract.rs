// Authored reduction of the array Index operation for the no-core provider.
mod index_contract {
    use crate::{Clone, Copy};

    impl Clone for usize {
        fn clone(&self) -> Self {
            *self
        }
    }
    impl Copy for usize {}

    #[lang = "index"]
    pub const trait Index<Idx: ?Sized> {
        #[rustc_diagnostic_item = "IndexOutput"]
        type Output: ?Sized;

        #[rustc_no_implicit_autorefs]
        #[track_caller]
        fn index(&self, index: Idx) -> &Self::Output;
    }

    unsafe extern "C" {
        safe fn abort() -> !;
    }

    impl<T> Index<usize> for [T; 1] {
        type Output = T;

        fn index(&self, index: usize) -> &T {
            let [item] = self;
            match index {
                0 => item,
                _ => abort(),
            }
        }
    }
}
