//! A macro crate whose own source uses another macro crate's entries. The
//! relay library re-exports probe's derive and attribute; they expand while
//! this crate is built, and `herald!` reports what they produced.
extern crate proc_macro;
use proc_macro::{Ident, Literal, Punct, Spacing, Span, TokenStream, TokenTree};

// A proc-macro crate exports only its entries, so the constants the probe
// entries add stay in a private module.
mod heard {
    use relay::Describe;

    #[derive(Describe)]
    #[describe(built)]
    pub struct Built;

    #[relay::label(heard)]
    pub fn heard() -> u8 {
        7
    }
}

fn string_const(name: &str, value: &str) -> [TokenTree; 9] {
    [
        TokenTree::Ident(Ident::new("pub", Span::call_site())),
        TokenTree::Ident(Ident::new("const", Span::call_site())),
        TokenTree::Ident(Ident::new(name, Span::call_site())),
        TokenTree::Punct(Punct::new(':', Spacing::Alone)),
        TokenTree::Punct(Punct::new('&', Spacing::Alone)),
        TokenTree::Ident(Ident::new("str", Span::call_site())),
        TokenTree::Punct(Punct::new('=', Spacing::Alone)),
        TokenTree::Literal(Literal::string(value)),
        TokenTree::Punct(Punct::new(';', Spacing::Alone)),
    ]
}

/// Adds `HERALD_DERIVED` and `HERALD_STAMPED`, the constants probe's derive
/// and attribute added to this crate, and `HERALD_CALLED` from the function
/// the attribute kept.
#[proc_macro]
pub fn herald(_input: TokenStream) -> TokenStream {
    let _ = heard::Built;
    let called = heard::heard().to_string();
    let mut output = TokenStream::new();
    output.extend(string_const("HERALD_DERIVED", heard::DESCRIBE_BUILT));
    output.extend(string_const("HERALD_STAMPED", heard::STAMP_HEARD));
    output.extend(string_const("HERALD_CALLED", &called));
    output
}
