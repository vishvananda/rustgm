extern crate proc_macro;

use proc_macro::{Literal, TokenStream, TokenTree};

#[proc_macro]
pub fn caught_panic(_input: TokenStream) -> TokenStream {
    let result = std::panic::catch_unwind(|| std::panic::panic_any(17_u32));
    let text = match result {
        Err(payload) if payload.downcast_ref::<u32>() == Some(&17) => "caught 17",
        _ => "wrong outcome",
    };
    TokenTree::Literal(Literal::string(text)).into()
}
