#![feature(gen_blocks, const_trait_impl, auto_traits)]
#![cfg_attr(not(rustc_oracle), feature(no_core, lang_items, rustc_attrs))]
#![cfg_attr(not(rustc_oracle), no_core)]
#![allow(internal_features)]

#[cfg(not(rustc_oracle))]
mod provider {
    // Authored source protocol; roles follow pinned core iter/traits and option.
    #[lang = "pointee_sized"]
    pub trait PointeeSized {}
    #[lang = "meta_sized"]
    pub trait MetaSized: PointeeSized {}
    #[lang = "sized"]
    pub trait Sized: MetaSized {}
    #[lang = "legacy_receiver"]
    pub trait LegacyReceiver: PointeeSized {}
    impl<T: PointeeSized> LegacyReceiver for &T {}
    impl<T: PointeeSized> LegacyReceiver for &mut T {}
    #[lang = "clone"]
    pub const trait Clone: Sized {
        #[lang = "clone_fn"]
        fn clone(&self) -> Self;
    }
    #[lang = "copy"]
    pub trait Copy: Clone {}
    #[lang = "freeze"]
    pub unsafe auto trait Freeze {}
    // Authored reduction of pinned core/iter/traits/{iterator,collect}.rs.
    impl Clone for u8 {
        fn clone(&self) -> Self {
            *self
        }
    }
    impl Copy for u8 {}
    impl Clone for bool {
        fn clone(&self) -> Self {
            *self
        }
    }
    impl Copy for bool {}

    #[lang = "Option"]
    pub enum Maybe<T> {
        #[lang = "Some"]
        Present(T),
        #[lang = "None"]
        Absent,
    }

    #[lang = "iterator"]
    pub const trait Iterator {
        type Item;
        #[lang = "next"]
        fn next(&mut self) -> Maybe<Self::Item>;
    }

    #[rustc_skip_during_method_dispatch(array, boxed_slice)]
    pub const trait IntoIterator {
        type Item;
        type IntoIter: Iterator<Item = Self::Item>;
        #[lang = "into_iter"]
        fn into_iter(self) -> Self::IntoIter;
    }

    #[lang = "fused_iterator"]
    pub trait FusedIterator: Iterator {}
}

unsafe extern "C" {
    fn rg_generator_effect();
    fn rg_generator_observe(value: u8);
}

fn main() {
    let _generator = gen {
        unsafe {
            rg_generator_effect();
        }
        let item = 7u8;
        yield item;
        yield item;
    };
    unsafe {
        rg_generator_observe(73);
    }
}
