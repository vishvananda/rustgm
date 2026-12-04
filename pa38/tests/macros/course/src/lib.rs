//! PA38's course macro crate, over the original proc-macro2, quote and
//! unicode-ident. Their build scripts and this host are compiled by RustGM.
extern crate proc_macro;

use proc_macro2::{Delimiter, Ident, Literal, Span, TokenStream, TokenTree};
use quote::{format_ident, quote};

/// `name = value, ...` becomes one upper-case `u32` constant per pair.
#[proc_macro]
pub fn constants(input: proc_macro::TokenStream) -> proc_macro::TokenStream {
    let trees: Vec<TokenTree> = TokenStream::from(input).into_iter().collect();
    let mut items = Vec::new();
    for pair in trees.split(|tree| matches!(tree, TokenTree::Punct(p) if p.as_char() == ',')) {
        let [TokenTree::Ident(name), TokenTree::Punct(_), value] = pair else {
            panic!("constants! takes `name = value` pairs");
        };
        let constant = format_ident!("{}", name.to_string().to_uppercase());
        items.push(quote! { pub const #constant: u32 = #value; });
    }
    quote! { #(#items)* }.into()
}

/// A string literal: each tree's kind and text, through proc-macro2's wrapper,
/// and the input printed whole.
#[proc_macro]
pub fn describe2(input: proc_macro::TokenStream) -> proc_macro::TokenStream {
    let input = TokenStream::from(input);
    let mut out = format!("whole {input}\n");
    walk(input, &mut out, 0);
    let literal = Literal::string(&out);
    quote! { #literal }.into()
}

fn walk(stream: TokenStream, out: &mut String, depth: usize) {
    for tree in stream {
        out.push_str(&"  ".repeat(depth));
        match tree {
            TokenTree::Group(group) => {
                let delimiter = match group.delimiter() {
                    Delimiter::Parenthesis => "paren",
                    Delimiter::Brace => "brace",
                    Delimiter::Bracket => "bracket",
                    Delimiter::None => "none",
                };
                out.push_str(&format!("group {delimiter}\n"));
                walk(group.stream(), out, depth + 1);
            }
            TokenTree::Ident(ident) => out.push_str(&format!("ident {ident}\n")),
            TokenTree::Punct(punct) => {
                out.push_str(&format!("punct {} {:?}\n", punct.as_char(), punct.spacing()));
            }
            TokenTree::Literal(literal) => out.push_str(&format!("literal {literal}\n")),
        }
    }
}

/// `repeat!(N, EXPR)`: an array of N copies of EXPR, built with quote's
/// repetition.
#[proc_macro]
pub fn repeat(input: proc_macro::TokenStream) -> proc_macro::TokenStream {
    let mut trees = TokenStream::from(input).into_iter();
    let Some(TokenTree::Literal(count)) = trees.next() else {
        panic!("repeat! takes a count");
    };
    let count: usize = count.to_string().parse().expect("repeat! takes an integer count");
    let _comma = trees.next();
    let expression: TokenStream = trees.collect();
    let copies = std::iter::repeat_n(&expression, count);
    quote! { [#(#copies),*] }.into()
}

/// A function named by the input, whose body names a new identifier made
/// with `Ident::new` at the call site.
#[proc_macro]
pub fn greeter(input: proc_macro::TokenStream) -> proc_macro::TokenStream {
    let name: Ident = match TokenStream::from(input).into_iter().next() {
        Some(TokenTree::Ident(name)) => name,
        _ => panic!("greeter! takes a name"),
    };
    let local = Ident::new("greeting", Span::call_site());
    let text = format!("hello from {name}");
    quote! {
        fn #name() -> &'static str {
            let #local = #text;
            #local
        }
    }
    .into()
}
