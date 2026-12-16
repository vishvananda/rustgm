use crate::edition::Edition;
use crate::source::Source;

use super::{Delimiter, Node, Tree, spacing};

pub(crate) fn print(trees: &[Tree], edition: Edition) -> String {
    let mut printer = Printer {
        text: String::new(),
        breaks: Vec::new(),
        edition,
    };
    printer.render(trees, 0, 0);
    printer.finish()
}

struct Printer {
    text: String,
    breaks: Vec<(usize, usize, usize)>,
    edition: Edition,
}

impl Printer {
    fn space(&mut self, indent: usize, depth: usize) {
        self.breaks.push((self.text.len(), indent, depth));
        self.text.push(' ');
    }

    fn render(&mut self, mut trees: &[Tree], indent: usize, depth: usize) {
        while let Some((tree, rest)) = trees.split_first() {
            trees = rest;
            if tree.spacing & spacing::DOC != 0
                && let Some(next) = render_doc(tree, trees, &mut self.text)
            {
                trees = next;
                continue;
            }
            match &tree.kind {
                Node::Ident(name, raw) => {
                    if *raw {
                        self.text.push_str("r#");
                    }
                    self.text.push_str(name);
                }
                Node::Punct(ch, _) => {
                    let (punct, size) = tree.punctuation(*ch, trees);
                    for &byte in &punct[..size] {
                        self.text.push(char::from(byte));
                    }
                    if size > 1 {
                        let last = &trees[size - 2];
                        trees = &trees[size - 1..];
                        if !trees.is_empty() && last.spacing & spacing::JOINT == 0 {
                            self.space(indent, depth);
                        }
                        continue;
                    }
                }
                Node::Literal(lit) => {
                    lit.spelling(&mut self.text);
                }
                Node::Group(delim, group) => {
                    let (open, close) = delim.pair();
                    let brace = *delim == Delimiter::Brace;
                    let pad =
                        brace && !group.stream.is_empty() && tree.spacing & spacing::OPEN == 0;
                    self.text.push_str(open);
                    if pad {
                        self.space(indent + 4, depth + 1);
                    }
                    self.render(&group.stream, indent + usize::from(brace) * 4, depth + 1);
                    if pad {
                        self.space(indent, depth);
                    }
                    self.text.push_str(close);
                }
            }
            if let Some(next) = trees.first()
                && (tree.spacing & spacing::JOINT == 0 && space_between(tree, next, self.edition)
                    || matches!((&tree.kind, &next.kind), (Node::Ident(..), Node::Ident(..))))
            {
                self.space(indent, depth);
            }
        }
    }

    fn finish(self) -> String {
        const MARGIN: usize = 78;
        if self.text.len() <= MARGIN || self.breaks.is_empty() {
            return self.text;
        }
        let mut out = String::with_capacity(self.text.len());
        let mut at = 0;
        let mut column = 0;
        // A break before a group must also account for the group's text.
        // Compute the next break at the same or an outer level in one pass.
        let mut next = vec![self.text.len(); self.breaks.len()];
        let mut pending = Vec::new();
        for (index, &(offset, _, depth)) in self.breaks.iter().enumerate() {
            while let Some(&(previous, previous_depth)) = pending.last() {
                if previous_depth < depth {
                    break;
                }
                next[previous] = offset;
                pending.pop();
            }
            pending.push((index, depth));
        }
        let mut newlines = self.text.match_indices('\n').map(|(at, _)| at).peekable();
        for ((offset, indent, _), next) in self.breaks.into_iter().zip(next) {
            let prefix = &self.text[at..offset];
            out.push_str(prefix);
            column = prefix
                .rsplit_once('\n')
                .map_or(column + prefix.len(), |(_, tail)| tail.len());
            at = offset + 1;
            while newlines.peek().is_some_and(|&newline| newline < at) {
                newlines.next();
            }
            let length = newlines.peek().map_or(next, |&newline| next.min(newline)) - at;
            if column + 1 + length > MARGIN.max(indent + 60) {
                out.push('\n');
                out.extend(std::iter::repeat_n(' ', indent));
                column = indent;
            } else {
                out.push(' ');
                column += 1;
            }
        }
        out.push_str(&self.text[at..]);
        out
    }
}

fn space_between(left: &Tree, right: &Tree, edition: crate::edition::Edition) -> bool {
    match (&left.kind, &right.kind) {
        (Node::Punct(b'.', _), right) if !matches!(right, Node::Punct(..)) => false,
        (left, Node::Punct(b',' | b';' | b'.', _)) if !matches!(left, Node::Punct(..)) => false,
        (Node::Ident(name, raw), Node::Punct(b'!', _))
            if *raw || !crate::identifier::is_keyword(name, edition) =>
        {
            false
        }
        (Node::Ident(name, raw), Node::Group(Delimiter::Parenthesis, _))
            if *raw
                || matches!(name.as_ref(), "fn" | "Self" | "pub")
                || !crate::identifier::is_keyword(name, edition) =>
        {
            false
        }
        (Node::Punct(b'$', _), Node::Ident(..))
        | (Node::Punct(b'#', _), Node::Group(Delimiter::Bracket, _)) => false,
        _ => true,
    }
}

fn render_doc<'a>(tree: &Tree, rest: &'a [Tree], text: &mut String) -> Option<&'a [Tree]> {
    let inner = matches!(rest.first()?.kind, Node::Punct(b'!', _));
    let (group, next) = rest.get(usize::from(inner)..)?.split_first()?;
    let Node::Group(Delimiter::Bracket, group) = &group.kind else {
        return None;
    };
    let [
        _,
        _,
        Tree {
            kind: Node::Literal(literal),
            ..
        },
    ] = group.stream.as_slice()
    else {
        return None;
    };
    let block = tree.spacing & spacing::BLOCK != 0;
    let source = format!("\"{}\"", literal.symbol);
    let source = Source::from_bytes(source.into_bytes()).ok()?;
    let literal = crate::lexer::Lexer::fragment(&source)
        .next_significant()
        .ok()??;
    let crate::literal::Literal::String(_, body) =
        crate::literal::decode(&source, literal).ok()??
    else {
        return None;
    };
    let body = std::str::from_utf8(&body).ok()?;
    text.push_str(match (block, inner) {
        (true, true) => "/*!",
        (true, false) => "/**",
        (false, true) => "//!",
        (false, false) => "///",
    });
    text.push_str(body);
    if block {
        text.push_str("*/");
    }
    if !next.is_empty() {
        text.push('\n');
        if block {
            text.push(' ');
        }
    }
    Some(next)
}
