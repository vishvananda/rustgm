//! PA38 token transport: macros that describe, rebuild and construct token
//! streams, so that a RustGM-built host and the compilation that runs it can
//! be compared with rustc, whose output is the oracle.
#![feature(proc_macro_span)]
extern crate proc_macro;

use proc_macro::{Delimiter, Group, Ident, Literal, Punct, Spacing, Span, TokenStream, TokenTree};

fn position(span: Span) -> String {
    format!(
        "{}:{}-{}:{} {:?} {:?}",
        span.start().line(),
        span.start().column(),
        span.end().line(),
        span.end().column(),
        span.source_text(),
        span.byte_range(),
    )
}

fn describe_stream(stream: TokenStream, out: &mut String, depth: usize) {
    for tree in stream {
        out.push_str(&"  ".repeat(depth));
        let span = tree.span();
        match &tree {
            TokenTree::Group(group) => {
                let name = match group.delimiter() {
                    Delimiter::Parenthesis => "paren",
                    Delimiter::Brace => "brace",
                    Delimiter::Bracket => "bracket",
                    Delimiter::None => "none",
                };
                out.push_str(&format!(
                    "group {name} open={} close={} text={:?}\n",
                    position(group.span_open()),
                    position(group.span_close()),
                    group.to_string()
                ));
                describe_stream(group.stream(), out, depth + 1);
                continue;
            }
            TokenTree::Punct(punct) => {
                out.push_str(&format!("punct {:?} {:?}", punct.as_char(), punct.spacing()))
            }
            TokenTree::Ident(ident) => out.push_str(&format!("ident {ident}")),
            TokenTree::Literal(literal) => out.push_str(&format!("literal {literal}")),
        }
        out.push_str(&format!(" at={}\n", position(span)));
    }
}

fn describe_all(input: TokenStream) -> String {
    let mut out = String::new();
    out.push_str(&format!("whole {:?}\n", input.to_string()));
    let rebuilt: TokenStream = input.clone().into_iter().collect();
    out.push_str(&format!("rebuilt {:?}\n", rebuilt.to_string()));
    describe_stream(input, &mut out, 0);
    out
}

/// A string literal describing the input.
#[proc_macro]
pub fn describe(input: TokenStream) -> TokenStream {
    TokenTree::Literal(Literal::string(&describe_all(input))).into()
}

/// Parses its string literal argument with `from_str` and describes the result.
#[proc_macro]
pub fn describe_str(input: TokenStream) -> TokenStream {
    let Some(TokenTree::Literal(literal)) = input.into_iter().next() else {
        panic!("describe_str takes a string literal");
    };
    let text = literal.to_string();
    let inner = &text[1..text.len() - 1];
    let unescaped = inner.replace("\\n", "\n").replace("\\\"", "\"");
    let parsed: TokenStream = unescaped.parse().expect("from_str failed");
    TokenTree::Literal(Literal::string(&describe_all(parsed))).into()
}

/// Compare parsing a single literal with parsing a stream containing trivia.
#[proc_macro]
pub fn literal_parsing(_input: TokenStream) -> TokenStream {
    let mut result = String::new();
    for text in ["1", "-1", "- 1", "/* leading */1", "1/* trailing */"] {
        result.push_str(&format!("{text}: {}\n", text.parse::<Literal>().is_ok()));
    }
    let docs: TokenStream = "/// first\r\n/// second\r\nitem".parse().unwrap();
    result.push_str(&docs.to_string());
    TokenTree::Literal(Literal::string(&result)).into()
}

/// The input stream, whole.
#[proc_macro]
pub fn echo(input: TokenStream) -> TokenStream {
    input
}

/// The input stream, rebuilt from its trees.
#[proc_macro]
pub fn rebuild(input: TokenStream) -> TokenStream {
    input.into_iter().collect()
}

/// `input * 3`, keeping the input whole.
#[proc_macro]
pub fn triple(input: TokenStream) -> TokenStream {
    let mut output = input;
    output.extend("* 3".parse::<TokenStream>().unwrap());
    output
}

/// `input * 3`, rebuilt from the input's trees.
#[proc_macro]
pub fn triple_rebuilt(input: TokenStream) -> TokenStream {
    let mut output: TokenStream = input.into_iter().collect();
    output.extend("* 3".parse::<TokenStream>().unwrap());
    output
}

/// Span arithmetic over the input: `join`, `start`, `end`, `resolved_at`,
/// `located_at` and the file a span names.
#[proc_macro]
pub fn spans(input: TokenStream) -> TokenStream {
    let trees: Vec<TokenTree> = input.into_iter().collect();
    let first = trees.first().expect("spans! takes tokens").span();
    let last = trees.last().expect("spans! takes tokens").span();
    let mut out = String::new();
    let joined = first.join(last);
    out.push_str(&format!("joined {:?}\n", joined.map(position)));
    out.push_str(&format!("start {}\n", position(first.start())));
    out.push_str(&format!("end {}\n", position(last.end())));
    out.push_str(&format!("resolved {}\n", position(first.resolved_at(Span::call_site()))));
    out.push_str(&format!("located {}\n", position(Span::call_site().located_at(last))));
    out.push_str(&format!("file {:?} {:?}\n", first.file(), first.local_file().is_some()));
    out.push_str(&format!("call {}\n", position(Span::call_site())));
    TokenTree::Literal(Literal::string(&out)).into()
}

/// Trees built by the macro: identifiers, punctuation, groups and every
/// literal constructor, printed one by one and as a stream.
#[proc_macro]
pub fn construct(_input: TokenStream) -> TokenStream {
    let span = Span::call_site();
    let mut inner = TokenStream::new();
    inner.extend([
        TokenTree::Ident(Ident::new("inner", span)),
        TokenTree::Punct(Punct::new(',', Spacing::Alone)),
    ]);
    let mut group = Group::new(Delimiter::Brace, inner);
    group.set_span(span);
    let trees = vec![
        TokenTree::Ident(Ident::new("built", span)),
        TokenTree::Ident(Ident::new_raw("type", span)),
        TokenTree::Punct(Punct::new('+', Spacing::Joint)),
        TokenTree::Punct(Punct::new('=', Spacing::Alone)),
        TokenTree::Punct(Punct::new('\'', Spacing::Joint)),
        TokenTree::Ident(Ident::new("life", span)),
        TokenTree::Group(group),
        TokenTree::Group(Group::new(Delimiter::None, "1 + 2".parse().unwrap())),
        TokenTree::Literal(Literal::u8_suffixed(7)),
        TokenTree::Literal(Literal::i32_unsuffixed(-3)),
        TokenTree::Literal(Literal::f64_suffixed(1.5)),
        TokenTree::Literal(Literal::f32_unsuffixed(2.0)),
        TokenTree::Literal(Literal::string("a\"b\n\u{7f}")),
        TokenTree::Literal(Literal::character('\'')),
        TokenTree::Literal(Literal::byte_character(b'\n')),
        TokenTree::Literal(Literal::byte_string(b"\x00\xff\"")),
        TokenTree::Literal(Literal::c_string(c"c\tz")),
        TokenTree::Literal("1_000i64".parse().unwrap()),
    ];
    let mut out = String::new();
    for tree in &trees {
        out.push_str(&format!("{tree}\n"));
    }
    let stream: TokenStream = trees.into_iter().collect();
    out.push_str(&format!("stream {stream}\n"));
    TokenTree::Literal(Literal::string(&out)).into()
}

/// `fn NAME() -> u32 { VALUE }` built from trees, for programs that call it.
#[proc_macro]
pub fn make_function(input: TokenStream) -> TokenStream {
    let mut trees = input.into_iter();
    let name = trees.next().expect("make_function! takes a name");
    let value = trees.nth(1).expect("make_function! takes `name, value`");
    let body: TokenStream = [value].into_iter().collect();
    let mut output = TokenStream::new();
    output.extend([
        TokenTree::Ident(Ident::new("fn", Span::call_site())),
        name,
        TokenTree::Group(Group::new(Delimiter::Parenthesis, TokenStream::new())),
        TokenTree::Punct(Punct::new('-', Spacing::Joint)),
        TokenTree::Punct(Punct::new('>', Spacing::Alone)),
        TokenTree::Ident(Ident::new("u32", Span::mixed_site())),
        TokenTree::Group(Group::new(Delimiter::Brace, body)),
    ]);
    output
}

/// A derive entry, which a bang invocation may not use.
#[proc_macro_derive(Thing, attributes(thing))]
pub fn thing(_input: TokenStream) -> TokenStream {
    TokenStream::new()
}

/// An attribute entry, which PA39 applies.
#[proc_macro_attribute]
pub fn marked(_attribute: TokenStream, item: TokenStream) -> TokenStream {
    item
}
