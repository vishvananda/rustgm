use std::io::{self, BufWriter, Write};

use crate::attribute::{Attribute, Attributes, Input, Syntax};
use crate::cfg::Options;
use crate::lexer::Kind;
use crate::source::{Diagnostic, Source};
use crate::token_output::{label, write_spelling};
use crate::token_tree::{Delimiter, DumpedForest, Forest, Style, Tree, TreeId, TreeKind};

pub(crate) fn emit(
    source: &Source,
    options: &Options,
    output: impl Write,
) -> io::Result<Option<Diagnostic>> {
    let (forest, attributes) = match analyze(source, options) {
        Ok(value) => value,
        Err(error) => return Ok(Some(error)),
    };
    let mut output = BufWriter::new(output);
    let leaves = forest.dump(|id, depth, tree| write_tree(source, &mut output, id, depth, tree))?;
    for (id, attribute) in attributes.records.iter().enumerate() {
        write_attribute(source, &leaves, &mut output, id, attribute)?;
    }
    writeln!(output, "eof {}", source.len())?;
    output.flush()?;
    Ok(None)
}

pub(crate) fn analyze<'a>(
    source: &'a Source,
    options: &'a Options,
) -> Result<(Forest, Attributes<'a>), Diagnostic> {
    let forest = Forest::collect(source)?;
    let mut attributes = Attributes::new(source, options);
    let mut roots = forest.roots();
    loop {
        attributes.read_at(&mut roots)?;
        if roots.next().is_none() {
            break;
        }
    }
    Ok((forest, attributes))
}

#[inline(always)]
fn write_tree(
    source: &Source,
    output: &mut impl Write,
    id: TreeId,
    depth: usize,
    tree: &Tree,
) -> io::Result<()> {
    let span = tree.span;
    let (start, end) = (span.start, span.end);
    match tree.kind {
        TreeKind::Group(delimiter) => {
            let after = tree.after(id);
            let label = match delimiter {
                Delimiter::Paren => "paren",
                Delimiter::Bracket => "bracket",
                Delimiter::Brace => "brace",
            };
            writeln!(output, "group {id} {depth} {label} {start} {end} {after}")
        }
        TreeKind::Leaf(kind) => {
            if let Some((style, body)) = tree.doc() {
                write!(
                    output,
                    "doc {id} {depth} {} {start} {end} ",
                    style_label(style)
                )?;
                quote(output, source.spelling(body))
            } else {
                write!(output, "token {id} {depth} {} {start} {end} ", label(kind))?;
                quote(output, source.spelling(span))
            }
        }
    }
}

fn write_attribute(
    source: &Source,
    leaves: &DumpedForest,
    output: &mut impl Write,
    id: usize,
    attribute: &Attribute,
) -> io::Result<()> {
    write!(output, "attribute {id} ")?;
    if let Some(parent) = attribute.parent {
        write!(output, "{parent}")?;
    } else {
        output.write_all(b"root")?;
    }

    let style = style_label(attribute.style);
    let safety = if attribute.unsafe_wrapped {
        "unsafe"
    } else {
        "safe"
    };
    let effect = attribute.effect.label();
    let (start, end) = (attribute.span.start, attribute.span.end);
    write!(output, " {style} {start} {end} {safety} {effect} ")?;
    match &attribute.syntax {
        Syntax::Doc(body) => {
            output.write_all(b"doc value ")?;
            quote(output, source.spelling(*body))
        }
        Syntax::Meta { path, input } => {
            write_path(source, leaves, output, path.clone())?;
            match input {
                Input::Word => output.write_all(b" word\n"),
                Input::Group(id) => writeln!(output, " group {id}"),
                Input::Value(range) => writeln!(output, " value {} {}", range.start, range.end),
            }
        }
    }
}

fn write_path(
    source: &Source,
    leaves: &DumpedForest,
    output: &mut impl Write,
    path: std::ops::Range<TreeId>,
) -> io::Result<()> {
    for tree in leaves.path(path) {
        let spelling = source.spelling(tree.span);
        let name = match tree.kind {
            TreeKind::Leaf(Kind::RawIdentifier) => &spelling[2..],
            _ => spelling,
        };
        output.write_all(name.as_bytes())?;
    }
    Ok(())
}

fn quote(output: &mut impl Write, spelling: &str) -> io::Result<()> {
    output.write_all(b"\"")?;
    write_spelling(output, spelling.as_bytes())?;
    output.write_all(b"\"\n")
}

fn style_label(style: Style) -> &'static str {
    match style {
        Style::Outer => "outer",
        Style::Inner => "inner",
    }
}
