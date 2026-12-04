//! PA38 isolation and failures: a host keeps its statics for a whole
//! compilation, keeps its own output out of the compilation's, and reports a
//! panic, an abort, a hang or bad output at the invocation.
extern crate proc_macro;

use proc_macro::{Literal, TokenStream, TokenTree};
use std::sync::atomic::{AtomicUsize, Ordering};

static CALLS: AtomicUsize = AtomicUsize::new(0);

fn string(text: &str) -> TokenStream {
    TokenTree::Literal(Literal::string(text)).into()
}

/// The number of earlier `counter!` invocations in this compilation.
#[proc_macro]
pub fn counter(_input: TokenStream) -> TokenStream {
    string(&CALLS.fetch_add(1, Ordering::Relaxed).to_string())
}

/// Writes to standard output and standard error, then expands to `"quiet"`.
#[proc_macro]
pub fn noisy(_input: TokenStream) -> TokenStream {
    println!("noisy: standard output");
    eprintln!("noisy: standard error");
    string("quiet")
}

/// The value of `PA38_DECLARED` in the macro's environment.
#[proc_macro]
pub fn environment(_input: TokenStream) -> TokenStream {
    string(&std::env::var("PA38_DECLARED").unwrap_or_else(|_| "absent".to_owned()))
}

/// What `from_str` reports for text that does not lex.
#[proc_macro]
pub fn lex_error(_input: TokenStream) -> TokenStream {
    match "\"unterminated".parse::<TokenStream>() {
        Ok(_) => string("lexed"),
        Err(error) => string(&format!("error: {error}")),
    }
}

/// An invocation of another macro of this crate, expanded in turn.
#[proc_macro]
pub fn nested(_input: TokenStream) -> TokenStream {
    "concat!(\"nested-\", isolation::counter!())".parse().unwrap()
}

/// Panics with a message.
#[proc_macro]
pub fn panic_message(_input: TokenStream) -> TokenStream {
    panic!("boom from the macro");
}

/// Panics with a payload that is not a string.
#[proc_macro]
pub fn panic_payload(_input: TokenStream) -> TokenStream {
    std::panic::panic_any(17_u32);
}

/// Aborts the host.
#[proc_macro]
pub fn abort(_input: TokenStream) -> TokenStream {
    std::process::abort();
}

/// Never returns.
#[proc_macro]
pub fn spin(_input: TokenStream) -> TokenStream {
    loop {
        std::hint::spin_loop();
    }
}

/// Output that is not an expression.
#[proc_macro]
pub fn unparsable(_input: TokenStream) -> TokenStream {
    "struct ;".parse().unwrap()
}

/// Output that reports its own error.
#[proc_macro]
pub fn refuse(_input: TokenStream) -> TokenStream {
    "compile_error!(\"refused by the macro\")".parse().unwrap()
}
