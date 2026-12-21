//! A derive macro that a library re-exports beside the trait it implements.
use proc_macro::{TokenStream, TokenTree};

macro_rules! register {
    ($entry:ident) => {
        #[proc_macro_derive(Describe)]
        pub fn $entry(input: TokenStream) -> TokenStream {
            describe(input)
        }
    };
}

register!(derive_describe);

fn describe(input: TokenStream) -> TokenStream {
    let mut tokens = input.into_iter();
    let mut name = String::new();
    while let Some(token) = tokens.next() {
        if let TokenTree::Ident(ident) = &token {
            if ident.to_string() == "struct" || ident.to_string() == "enum" {
                if let Some(TokenTree::Ident(next)) = tokens.next() {
                    name = next.to_string();
                }
                break;
            }
        }
    }
    format!(
        "impl ::facade::Describe for {name} {{ \
             fn describe() -> ::std::string::String {{ \
                 ::std::format!(\"{name} ({{}} letters, derive debug {debug})\", {len}) \
             }} \
         }}",
        len = name.len(),
        debug = cfg!(debug_assertions)
    )
    .parse()
    .unwrap()
}
