extern crate proc_macro;
use proc_macro::TokenStream;

#[proc_macro]
pub fn emit_try_macro(_input: TokenStream) -> TokenStream {
    "macro_rules! try_val { ($e:expr) => { { let try = $e; try } }; }"
        .parse()
        .unwrap()
}

#[proc_macro_attribute]
pub fn replace_enum(_attr: TokenStream, _item: TokenStream) -> TokenStream {
    "#[derive(Copy, Clone, PartialEq, Eq)] pub struct Replaced(pub u8);"
        .parse()
        .unwrap()
}
