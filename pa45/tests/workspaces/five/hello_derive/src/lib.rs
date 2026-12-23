extern crate proc_macro;
use proc_macro::{TokenStream, TokenTree};

#[proc_macro_derive(Hello)]
pub fn derive_hello(input: TokenStream) -> TokenStream {
    let mut tokens = input.into_iter();
    let mut name = None;
    while let Some(token) = tokens.next() {
        if let TokenTree::Ident(ident) = &token {
            if ident.to_string() == "struct" {
                name = tokens.next().map(|token| token.to_string());
                break;
            }
        }
    }
    let name = name.expect("a struct");
    format!("impl Hello for {name} {{ fn hello() -> String {{ String::from(\"hello from {name}\") }} }}")
        .parse()
        .unwrap()
}
