//! The host's text callbacks, answered by `RustGM`'s lexer as rustc answers
//! them with its own (`rustc_expand/src/proc_macro_server.rs`): `from_str`,
//! `literal_from_str` and identifier validation. Every tree takes the call
//! site's span.
use super::{reentry::punctuation, trees::doc};
use crate::{
    expand::procedural::{
        codec::{Delimiter, Group, Literal, LiteralKind, Spaced, Spacing, Tree},
        literals,
    },
    lex::{
        Lexer,
        token::{Kind, Punctuation, Token},
    },
};
use unicode_normalization::UnicodeNormalization;

fn tokens(text: &str) -> Result<Vec<Token>, &'static str> {
    let mut lexer = Lexer::new(text).map_err(|e| e.message)?;
    let mut tokens = Vec::new();
    while let Some(token) = lexer.next_token().map_err(|e| e.message)? {
        tokens.push(token);
    }
    Ok(tokens)
}

fn trivia(kind: Kind) -> bool {
    matches!(
        kind,
        Kind::Whitespace | Kind::LineComment | Kind::BlockComment
    )
}

fn spaced(tree: Tree, joint: bool) -> Spaced {
    Spaced {
        tree,
        spacing: Spacing {
            joint,
            ..Spacing::default()
        },
    }
}

/// `TokenStream::from_str`: the text's trees, spaced as rustc's lexer
/// spaces them. A token is joint when the next follows with no whitespace
/// or comment between; punctuation is bridge-joint only before punctuation.
pub(super) fn stream(text: &str, span: u32) -> Result<Vec<Spaced>, &'static str> {
    let tokens = tokens(text)?;
    let mut stack: Vec<(Delimiter, bool, Vec<Spaced>)> = Vec::new();
    let mut trees = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        if trivia(token.kind) {
            continue;
        }
        let spelling = &text[token.start as usize..token.end as usize];
        let next = tokens.get(index + 1).filter(|next| !trivia(next.kind));
        let joint = next.is_some();
        let out = stack.last_mut().map_or(&mut trees, |(_, _, trees)| trees);
        match token.kind {
            Kind::Punctuation(
                punctuation @ (Punctuation::OpenParen
                | Punctuation::OpenBrace
                | Punctuation::OpenBracket),
            ) => {
                let delimiter = match punctuation {
                    Punctuation::OpenParen => Delimiter::Parenthesis,
                    Punctuation::OpenBrace => Delimiter::Brace,
                    _ => Delimiter::Bracket,
                };
                stack.push((delimiter, joint, Vec::new()));
            }
            Kind::Punctuation(
                punctuation @ (Punctuation::CloseParen
                | Punctuation::CloseBrace
                | Punctuation::CloseBracket),
            ) => {
                let expected = match punctuation {
                    Punctuation::CloseParen => Delimiter::Parenthesis,
                    Punctuation::CloseBrace => Delimiter::Brace,
                    _ => Delimiter::Bracket,
                };
                let (delimiter, open, stream) =
                    stack.pop().ok_or("unexpected closing delimiter")?;
                if delimiter != expected {
                    return Err("mismatched closing delimiter");
                }
                stack
                    .last_mut()
                    .map_or(&mut trees, |(_, _, trees)| trees)
                    .push(Spaced {
                        tree: Tree::Group(Group {
                            delimiter,
                            open: span,
                            close: span,
                            entire: span,
                            stream,
                        }),
                        spacing: Spacing {
                            joint,
                            open,
                            ..Spacing::default()
                        },
                    });
            }
            _ => leaf(token.kind, spelling, span, (joint, next), out)?,
        }
    }
    if stack.is_empty() {
        Ok(trees)
    } else {
        Err("unclosed delimiter")
    }
}

/// The trees for one token that is not a delimiter.
fn leaf(
    kind: Kind,
    spelling: &str,
    span: u32,
    (joint, next): (bool, Option<&Token>),
    out: &mut Vec<Spaced>,
) -> Result<(), &'static str> {
    match kind {
        Kind::Punctuation(Punctuation::Underscore) | Kind::Identifier | Kind::RawIdentifier => {
            out.push(spaced(
                Tree::Ident {
                    symbol: spelling.trim_start_matches("r#").nfc().collect(),
                    raw: kind == Kind::RawIdentifier,
                    span,
                },
                joint,
            ));
        }
        Kind::Punctuation(_) => {
            let before = next.is_some_and(|next| punctuation(next.kind));
            let count = spelling.len();
            for (position, ch) in spelling.bytes().enumerate() {
                let last = position + 1 == count;
                out.push(spaced(
                    Tree::Punct {
                        ch,
                        joint: !last || before,
                        span,
                    },
                    !last || joint,
                ));
            }
        }
        Kind::Lifetime | Kind::RawLifetime => {
            let name = &spelling[1..];
            out.push(spaced(
                Tree::Punct {
                    ch: b'\'',
                    joint: true,
                    span,
                },
                true,
            ));
            out.push(spaced(
                Tree::Ident {
                    symbol: name.trim_start_matches("r#").nfc().collect(),
                    raw: name.starts_with("r#"),
                    span,
                },
                joint,
            ));
        }
        Kind::OuterLineDoc | Kind::InnerLineDoc | Kind::OuterBlockDoc | Kind::InnerBlockDoc => {
            out.extend(doc(kind, spelling, span, joint)?);
        }
        _ => {
            let (literal, symbol, suffix) =
                literals::parts(kind, spelling).ok_or("token has no bridge form")?;
            out.push(spaced(
                Tree::Literal(Literal {
                    kind: literal,
                    symbol: symbol.to_owned(),
                    suffix: suffix.map(str::to_owned),
                    span,
                }),
                joint,
            ));
        }
    }
    Ok(())
}

/// `Literal::from_str`: exactly one literal, which a number may precede
/// with `-` and nothing else may surround.
pub(super) fn literal(text: &str, span: u32) -> Result<Literal, &'static str> {
    let refused = "cannot parse string into literal";
    let tokens = tokens(text)?;
    let (minus, token) = match tokens.as_slice() {
        [token] => (false, token),
        [
            Token {
                kind: Kind::Punctuation(Punctuation::Minus),
                ..
            },
            token,
        ] => (true, token),
        _ => return Err(refused),
    };
    let spelling = &text[token.start as usize..token.end as usize];
    let (kind, symbol, suffix) = literals::parts(token.kind, spelling).ok_or(refused)?;
    if minus && !matches!(kind, LiteralKind::Integer | LiteralKind::Float) {
        return Err(refused);
    }
    Ok(Literal {
        kind,
        symbol: if minus {
            format!("-{symbol}")
        } else {
            symbol.to_owned()
        },
        suffix: suffix.map(str::to_owned),
        span,
    })
}

/// `symbol_normalize_and_validate_ident`: the NFC form, when it is one
/// identifier. Keywords and `_` are identifiers here; `r#` is not.
pub(super) fn identifier(text: &str) -> Option<String> {
    let normal: String = text.nfc().collect();
    match tokens(&normal).ok()?.as_slice() {
        [
            Token {
                kind: Kind::Identifier | Kind::Punctuation(Punctuation::Underscore),
                ..
            },
        ] => Some(normal),
        _ => None,
    }
}
