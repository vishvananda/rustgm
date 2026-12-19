//! PA38 generated entries: rustc collects a crate's entries after expansion,
//! so a function-like entry that a `macro_rules!` expansion defines at the
//! crate root is an entry like a written one, in the expansion's place.
extern crate proc_macro;

use proc_macro::{Literal, TokenStream, TokenTree};

fn string(text: &str) -> TokenStream {
    TokenTree::Literal(Literal::string(text)).into()
}

/// A written entry.
#[proc_macro]
pub fn written(_input: TokenStream) -> TokenStream {
    string("written")
}

/// One entry per name, each expanding to its own name.
macro_rules! entries {
    ($($name:ident)*) => {$(
        #[proc_macro]
        pub fn $name(_input: TokenStream) -> TokenStream {
            string(stringify!($name))
        }
    )*};
}

entries![first second];

/// An expansion that invokes `entries!` in turn.
macro_rules! nested {
    ($name:ident) => {
        entries![$name];
    };
}

nested!(third);

// An inactive invocation defines nothing.
#[cfg(any())]
entries![inactive];

// A definition alone defines nothing either.
#[allow(unused_macros)]
macro_rules! never_invoked {
    () => {
        #[proc_macro]
        pub fn uninvoked(_input: TokenStream) -> TokenStream {
            string("uninvoked")
        }
    };
}
