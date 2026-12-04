//! PA39 probes: each entry reports the tokens it receives as a string
//! constant, so a target program prints exactly what the host was given.
//!
//! A report writes each tree followed by one space. A group shows its
//! delimiters, `$(` and `)$` for an invisible one; a joint punctuation is
//! followed by `~`.
extern crate proc_macro;
use proc_macro::{Delimiter, Ident, Literal, Punct, Spacing, Span, TokenStream, TokenTree};

fn report(stream: TokenStream, out: &mut String) {
    for tree in stream {
        match tree {
            TokenTree::Group(group) => {
                let (open, close) = match group.delimiter() {
                    Delimiter::Parenthesis => ("(", ")"),
                    Delimiter::Brace => ("{", "}"),
                    Delimiter::Bracket => ("[", "]"),
                    Delimiter::None => ("$(", ")$"),
                };
                out.push_str(open);
                out.push(' ');
                report(group.stream(), out);
                out.push_str(close);
            }
            TokenTree::Punct(punct) => {
                out.push(punct.as_char());
                if punct.spacing() == Spacing::Joint {
                    out.push('~');
                }
            }
            TokenTree::Ident(ident) => out.push_str(&ident.to_string()),
            TokenTree::Literal(literal) => out.push_str(&literal.to_string()),
        }
        out.push(' ');
    }
}

fn described(stream: TokenStream) -> String {
    let mut out = String::new();
    report(stream, &mut out);
    out
}

/// The name after the item's `struct`, `enum`, `union`, `fn` or `const`.
fn item_name(item: &TokenStream) -> Ident {
    let mut trees = item.clone().into_iter();
    while let Some(tree) = trees.next() {
        let TokenTree::Ident(word) = &tree else {
            continue;
        };
        let keyword = matches!(
            word.to_string().as_str(),
            "struct" | "enum" | "union" | "fn" | "const" | "static" | "mod"
        );
        if keyword {
            if let Some(TokenTree::Ident(name)) = trees.next() {
                return name;
            }
        }
    }
    Ident::new("unnamed", Span::call_site())
}

fn string_const(name: &str, value: &str) -> TokenStream {
    TokenStream::from_iter([
        TokenTree::Ident(Ident::new("pub", Span::call_site())),
        TokenTree::Ident(Ident::new("const", Span::call_site())),
        TokenTree::Ident(Ident::new(name, Span::call_site())),
        TokenTree::Punct(Punct::new(':', Spacing::Alone)),
        TokenTree::Punct(Punct::new('&', Spacing::Alone)),
        TokenTree::Ident(Ident::new("str", Span::call_site())),
        TokenTree::Punct(Punct::new('=', Spacing::Alone)),
        TokenTree::Literal(Literal::string(value)),
        TokenTree::Punct(Punct::new(';', Spacing::Alone)),
    ])
}

/// Adds `DESCRIBE_<NAME>` reporting the item it derives from.
#[proc_macro_derive(Describe, attributes(describe))]
pub fn describe(input: TokenStream) -> TokenStream {
    let name = item_name(&input).to_string().to_uppercase();
    string_const(&format!("DESCRIBE_{name}"), &described(input))
}

/// Keeps the item and adds `STAMP_<ARGUMENT>` reporting the item it saw.
#[proc_macro_attribute]
pub fn stamp(attribute: TokenStream, item: TokenStream) -> TokenStream {
    let label = attribute.to_string().to_uppercase();
    let mut output = item.clone();
    output.extend(string_const(&format!("STAMP_{label}"), &described(item)));
    output
}

/// Replaces the item with `REPLACED_<NAME>` reporting its arguments.
#[proc_macro_attribute]
pub fn replace(attribute: TokenStream, item: TokenStream) -> TokenStream {
    let name = item_name(&item).to_string().to_uppercase();
    string_const(&format!("REPLACED_{name}"), &described(attribute))
}

/// Emits `struct Inner;` carrying a derive of its own, which expands next.
#[proc_macro_attribute]
pub fn nest(_attribute: TokenStream, item: TokenStream) -> TokenStream {
    let mut output: TokenStream = "#[derive(probe::Describe)] #[describe(inner)] pub struct Inner;"
        .parse()
        .unwrap_or_default();
    output.extend(item);
    output
}

/// Puts `#[probe::stamp(<ARGUMENT>)]` on the item, which expands next.
#[proc_macro_attribute]
pub fn again(attribute: TokenStream, item: TokenStream) -> TokenStream {
    let mut output: TokenStream = format!("#[probe::stamp({attribute})]")
        .parse()
        .unwrap_or_default();
    output.extend(item);
    output
}
