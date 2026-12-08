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
    impl Clone for u32 {
        fn clone(&self) -> Self {
            *self
        }
    }
    impl Copy for u32 {}
    impl Clone for bool {
        fn clone(&self) -> Self {
            *self
        }
    }
    impl Copy for bool {}

    #[lang = "Option"]
    pub enum Maybe<T> {
        #[lang = "Some"]
        Some(T),
        #[lang = "None"]
        None,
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
    fn rg_generator_advance(value: u8) -> u8;
    fn rg_generator_observe(value: u8);
    fn rg_generator_step(value: u8, wide: u32) -> u8;
}

#[cfg(not(rustc_oracle))]
use provider::{Iterator, Maybe};
#[cfg(rustc_oracle)]
use core::option::Option as Maybe;

fn observe(value: Maybe<u8>) {
    let item = match value {
        Maybe::Some(value) => value,
        Maybe::None => 255u8,
    };
    unsafe {
        rg_generator_observe(item);
    }
}

unsafe extern "C" {
    fn rg_generator_set_arm(arm: bool);
    fn rg_generator_arm() -> bool;
    fn rg_generator_loop(value: u8) -> bool;
    fn rg_generator_emit(value: u8) -> bool;
}

fn branch(arm: bool) {
    unsafe {
        rg_generator_set_arm(arm);
    }
    let mut stream = gen {
        let saved = 7u8;
        if unsafe { rg_generator_arm() } {
            let first = 31u8;
            yield first;
        } else {
            let first = 53u8;
            yield first;
        }
        yield saved;
    };
    observe(stream.next());
    observe(stream.next());
    observe(stream.next());
}

fn main() {
    let mut stream = gen {
        unsafe {
            rg_generator_effect();
        }
        let mut item = 7u8;
        yield item;
        item = unsafe { rg_generator_advance(item) };
        yield item;
    };
    unsafe {
        rg_generator_observe(73);
    }
    observe(stream.next());
    observe(Iterator::next(&mut stream));
    observe(stream.next());
    observe(stream.next());

    branch(true);
    branch(false);

    let mut stream = gen {
        let mut counter = 3u8;
        while unsafe { rg_generator_loop(counter) } {
            let snapshot = counter;
            if unsafe { rg_generator_emit(snapshot) } {
                yield snapshot;
            }
            counter = unsafe { rg_generator_advance(counter) };
        }
    };
    observe(stream.next());
    observe(stream.next());
    observe(stream.next());
    observe(stream.next());

    captures();
}

fn captures() {
    let mut small = 7u8;
    let mut wide = 3735928559u32;
    let mut stream = gen move {
        unsafe {
            rg_generator_effect();
        }
        yield small;
        yield unsafe { rg_generator_step(small, wide) };
    };
    small = 93u8;
    wide = 0u32;
    unsafe {
        rg_generator_observe(small);
        rg_generator_step(0, wide);
    }
    observe(stream.next());
    observe(Iterator::next(&mut stream));
    observe(stream.next());
    observe(stream.next());
}
