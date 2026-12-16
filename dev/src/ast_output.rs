mod items;

use std::fmt;
use std::io::{self, BufWriter, Write};

use crate::cfg::Options;
use crate::literal_output::write_literal;
use crate::parser;
use crate::source::{Diagnostic, Source, Span};
use crate::syntax::configuration::Configuration;
use crate::syntax::{Arena, Node, NodeId, Syntax};
use crate::token_output::write_spelling;

pub(crate) fn emit(source: &Source, output: impl Write) -> io::Result<Option<Diagnostic>> {
    let (arena, root) = match parser::parse(source) {
        Ok(syntax) => syntax,
        Err(error) => return Ok(Some(error)),
    };
    write_ast(source, &arena, root, None, output)?;
    Ok(None)
}

pub(crate) fn emit_crate(
    source: &Source,
    options: &Options,
    output: impl Write,
) -> io::Result<Option<Diagnostic>> {
    let (arena, root, configuration) = match parser::parse_crate(source, options) {
        Ok(parsed) => parsed,
        Err(error) => return Ok(Some(error)),
    };
    write_ast(source, &arena, root, Some(&configuration), output)?;
    Ok(None)
}

pub(crate) fn write_ast(
    source: &Source,
    arena: &Arena,
    root: NodeId,
    configuration: Option<&Configuration>,
    output: impl Write,
) -> io::Result<()> {
    let mut output = BufWriter::new(output);
    if let Some(configuration) = configuration {
        write_configuration(&mut output, arena, configuration)?;
    }
    for (id, node) in arena.nodes() {
        write_node(&mut output, source, arena, id, node)?;
    }
    write_captures(&mut output, source, arena)?;
    writeln!(output, "root {root}\neof {}", source.len())?;
    output.flush()
}

pub(crate) fn write_expanded(
    output: &mut impl Write,
    source: &Source,
    arena: &Arena,
    root: NodeId,
    configuration: &Configuration,
) -> io::Result<()> {
    write_configuration(output, arena, configuration)?;
    for (id, node) in arena.nodes() {
        write_node(output, source, arena, id, node)?;
    }
    write_captures(output, source, arena)?;
    writeln!(output, "root {root}\neof {}", source.len())
}

fn write_captures(output: &mut impl Write, source: &Source, arena: &Arena) -> io::Result<()> {
    write_attribute_captures(output, source, arena)?;
    for (id, trees) in arena.captures.iter().enumerate() {
        let span = arena.forest.nodes[trees.start as usize].span;
        write!(
            output,
            "capture {id} {} {} {}",
            span.start,
            span.end,
            trees.end - trees.start
        )?;
        quote(output, source, Some(span))?;
        output.write_all(b"\n")?;
    }
    Ok(())
}

fn write_attribute_captures(
    output: &mut impl Write,
    source: &Source,
    arena: &Arena,
) -> io::Result<()> {
    for (id, capture) in arena.attributes.iter().enumerate() {
        use crate::token_tree::Style;
        let style = match capture.style {
            Style::Outer => "outer",
            Style::Inner => "inner",
        };
        write!(
            output,
            "attribute-capture {id} {style} {} {}",
            capture.span.start, capture.span.end
        )?;
        quote(output, source, Some(capture.span))?;
        output.write_all(b"\n")?;
    }
    Ok(())
}

fn write_configuration(
    output: &mut impl Write,
    arena: &Arena,
    configuration: &Configuration,
) -> io::Result<()> {
    for owner in &configuration.owners {
        writeln!(output, "configured {} {}", owner.node, owner.enabled)?;
        for id in owner.effects.clone() {
            let effect = &configuration.effects[id as usize];
            write!(
                output,
                "attribute-effect {} {id} {} ",
                owner.node, effect.capture
            )?;
            if let Some(parent) = effect.parent {
                write!(output, "{}", parent.get() - 1)?;
            } else {
                output.write_all(b"root")?;
            }
            writeln!(output, " {}", effect.effect.label())?;
        }
    }
    output.write_all(b"active [")?;
    let mut first = true;
    for index in 0..arena.len() {
        let node = NodeId::new(index);
        if configuration.is_active(node) {
            if !first {
                output.write_all(b",")?;
            }
            write!(output, "{node}")?;
            first = false;
        }
    }
    output.write_all(b"]\n")
}

fn write_node(
    output: &mut impl Write,
    source: &Source,
    arena: &Arena,
    id: NodeId,
    node: &Node,
) -> io::Result<()> {
    let Span { start, end } = node.span;
    write!(output, "node {id} {start} {end} ")?;
    let list = |children| List(arena, children);
    match node.kind {
        Syntax::Literal(literal) => {
            writeln!(output, "literal {literal}")?;
            write!(output, "value {literal} ")?;
            return arena.literals.with(source, literal, |value| {
                write_literal(output, node.span, value)
            });
        }
        Syntax::Name | Syntax::MethodName(_) => {
            output.write_all(b"name")?;
            let spelling = if let Syntax::MethodName(name) = node.kind {
                name
            } else {
                node.span
            };
            quote(output, source, Some(spelling))?;
        }
        Syntax::Path(absolute, segments) => write!(output, "path {absolute} {}", list(segments))?,
        Syntax::CrateRoot => write!(output, "crate-root 0")?,
        Syntax::Group(child) => write!(output, "group {child}")?,
        Syntax::Expansion(children, tail) => write!(
            output,
            "expansion {} tail={}",
            list(children),
            Optional(tail)
        )?,
        Syntax::Tuple(children) => write!(output, "tuple {}", list(children))?,
        Syntax::AssemblyArguments(templates, operands, options, abis) => {
            write!(
                output,
                "assembly-arguments {} options={options} {}",
                list(templates),
                list(operands)
            )?;
            if !abis.is_empty() {
                write!(output, " clobber-abis={}", abis.wire())?;
            }
        }
        Syntax::AssemblyValueOperand(value, name, class) => {
            write!(output, "assembly-value-operand {class:?} {value}")?;
            quote(output, source, Some(name))?;
        }
        Syntax::AssemblyOperand(input, result, name, class, _) => {
            write!(
                output,
                "assembly-operand {class:?} input={} output={}",
                Optional(input),
                Optional(result)
            )?;
            quote(output, source, Some(name))?;
        }
        Syntax::AssemblyAssignment(place, result) => {
            write!(output, "assembly-assignment {place} {result}")?;
        }
        Syntax::AssemblyOutputs(packet, places) => {
            write!(output, "assembly-outputs {packet} {}", list(places))?;
        }
        Syntax::InlineAssembly(template, inputs) => write!(
            output,
            "inline-assembly template={template} {}",
            list(inputs)
        )?,
        Syntax::AssemblyWord(index, wide) => {
            write!(output, "assembly-word {index}")?;
            if wide {
                write!(output, " 64")?;
            }
        }
        Syntax::NakedAssembly(template, inputs) => write!(
            output,
            "naked-assembly template={template} {}",
            list(inputs)
        )?,
        Syntax::GlobalAssembly(template, inputs) => write!(
            output,
            "global-assembly template={template} {}",
            list(inputs)
        )?,
        Syntax::AssemblyPointer(index) => write!(output, "assembly-pointer {index}")?,
        Syntax::AssemblyRegisterValue(index) => write!(output, "assembly-register-value {index}")?,
        Syntax::MemoryAssembly(op, inputs, order) => write!(
            output,
            "assembly {} {} order={order}",
            op.instruction().name(),
            list(inputs)
        )?,
        Syntax::CpuId([first, second], reverse) => {
            write!(output, "cpuid {first} {second} {reverse}")?;
        }
        Syntax::DivideWide([first, second, third], order) => {
            write!(output, "div-wide {first} {second} {third} {order}")?;
        }
        Syntax::FloatAssembly(op, [first, second, third], order) => write!(
            output,
            "assembly {} {} {} {} order={order}",
            op.name(),
            Optional(first),
            Optional(second),
            Optional(third)
        )?,
        Syntax::MaskedAssembly(op, [first, second, third], order) => {
            let (mnemonic, mode, _) = op.describe();
            write!(
                output,
                "assembly {mnemonic} {mode:?} {} {} {} order={order}",
                Optional(first),
                Optional(second),
                Optional(third)
            )?;
        }
        Syntax::StreamingStore(op, [first, second], address_first) => {
            write!(
                output,
                "streaming-store {} {first} {second} {address_first}",
                op.describe().mnemonic
            )?;
        }
        Syntax::StreamingLoad(op, address) => {
            write!(
                output,
                "streaming-load {} {address}",
                op.describe().mnemonic
            )?;
        }
        Syntax::ScalarAssembly(op, inputs, invert) => {
            write!(
                output,
                "assembly {} {} {} {invert}",
                op.mnemonic(),
                Optional(inputs[0]),
                Optional(inputs[1])
            )?;
        }
        Syntax::Array(children) => write!(output, "array {}", list(children))?,
        Syntax::Repeat(value, count) => write!(output, "repeat {value} {count}")?,
        Syntax::Unary(op, value) => write!(output, "unary {} {value}", op.spelling())?,
        Syntax::Binary(op, left, right) => write!(
            output,
            "binary {} {left} {right}",
            source.spelling(op.span())
        )?,
        Syntax::Range(inclusive, from, to) => write!(
            output,
            "range {inclusive} {} {}",
            Optional(from),
            Optional(to)
        )?,
        Syntax::Cast(value, ty) => write!(output, "cast {value} {ty}")?,
        Syntax::Call(callee, arguments) => write!(output, "call {callee} {}", list(arguments))?,
        Syntax::MethodCall(receiver, name, arguments) => {
            write!(output, "method-call {receiver}")?;
            quote(output, source, Some(name))?;
            write!(output, " {}", list(arguments))?;
        }
        Syntax::Index(value, index) => write!(output, "index {value} {index}")?,
        Syntax::Field(value, name) => {
            write!(output, "field {value}")?;
            quote(output, source, Some(name))?;
        }
        Syntax::Struct(path, fields, base) => {
            write!(output, "struct {path} {} {}", list(fields), Optional(base))?;
        }
        Syntax::FieldInit(name, value) => {
            output.write_all(b"field-init")?;
            quote(output, source, Some(name))?;
            write!(output, " {value}")?;
        }
        Syntax::Block(flavor, statements, tail) => write!(
            output,
            "block {flavor:?} {} {}",
            list(statements),
            Optional(tail)
        )?,
        Syntax::TryBlock(block) => write!(output, "try-block {block}")?,
        Syntax::EmptyStatement => output.write_all(b"empty-statement")?,
        Syntax::Statement(value, _) => write!(output, "statement {value}")?,
        Syntax::Let {
            super_let,
            pattern,
            ty,
            value,
            otherwise,
        } => write!(
            output,
            "{} {pattern} {} {} {}",
            if super_let { "super-let" } else { "let" },
            Optional(ty),
            Optional(value),
            Optional(otherwise)
        )?,
        Syntax::LetCondition(pattern, value) => write!(output, "let-condition {pattern} {value}")?,
        Syntax::If(condition, yes, no) => write!(output, "if {condition} {yes} {}", Optional(no))?,
        Syntax::Loop(body) => write!(output, "loop {body}")?,
        Syntax::While(condition, body) => write!(output, "while {condition} {body}")?,
        Syntax::For(pattern, iterator, body) => write!(output, "for {pattern} {iterator} {body}")?,
        Syntax::Label(label, value) => {
            output.write_all(b"label")?;
            quote(output, source, Some(label))?;
            write!(output, " {value}")?;
        }
        Syntax::Return(value) => write!(output, "return {}", Optional(value))?,
        Syntax::Break(label, value) => {
            output.write_all(b"break")?;
            quote(output, source, label)?;
            write!(output, " {}", Optional(value))?;
        }
        Syntax::Yield(value) => write!(output, "yield {}", Optional(value))?,
        Syntax::Continue(label) => {
            output.write_all(b"continue")?;
            quote(output, source, label)?;
        }
        Syntax::Match(scrutinee, arms) => write!(output, "match {scrutinee} {}", list(arms))?,
        Syntax::Arm(pattern, guard, value) => {
            write!(output, "arm {pattern} {} {value}", Optional(guard))?;
        }
        Syntax::Closure {
            moving,
            asynchronous,
            static_,
            parameters,
            result,
            body,
        } => write!(
            output,
            "{}closure {moving} {asynchronous} {} {} {body}",
            if static_ { "static-" } else { "" },
            list(parameters),
            Optional(result)
        )?,
        Syntax::ConstClosure(closure) => write!(output, "const-closure {closure}")?,
        Syntax::Parameter(pattern, ty) => write!(output, "parameter {pattern} {}", Optional(ty))?,
        Syntax::Macro(path, capture) => write!(output, "macro {path} {capture}")?,
        Syntax::Binding {
            mutable,
            by_ref,
            name,
            subpattern,
        } => {
            write!(output, "binding {mutable} {by_ref}")?;
            quote(output, source, Some(name))?;
            write!(output, " {}", Optional(subpattern))?;
        }
        Syntax::Wildcard => output.write_all(b"wildcard")?,
        Syntax::RestPattern => output.write_all(b"rest-pattern")?,
        Syntax::InferType => output.write_all(b"infer-type")?,
        Syntax::NeverType => output.write_all(b"never-type")?,
        Syntax::Pattern(flavor, path, children) => write!(
            output,
            "pattern {flavor:?} {} {}",
            Optional(path),
            list(children)
        )?,
        Syntax::ReferencePattern(mutable, pattern) => {
            write!(output, "reference-pattern {mutable} {pattern}")?;
        }
        Syntax::Type(flavor, children) => write!(output, "type {flavor:?} {}", list(children))?,
        Syntax::Crate(children) => write!(output, "crate {}", list(children))?,
        Syntax::Item(item, modifier) => {
            writeln!(output, "item {}", item.0)?;
            return items::write_item(output, source, arena, item, modifier);
        }
        Syntax::Attributed(first, end, child) => {
            write!(output, "attributed {first} {end} {child}")?;
        }
        Syntax::DeferredLiteral(kind, _) => {
            write!(
                output,
                "deferred-literal {}",
                crate::token_output::label(kind)
            )?;
            quote(output, source, Some(node.span))?;
        }
        Syntax::Applied(base, arguments, result, _) => write!(
            output,
            "applied {base} {} {}",
            list(arguments),
            Optional(result)
        )?,
        Syntax::Qualified(ty, trait_path, rest) => {
            write!(output, "qualified {ty} {} {rest}", Optional(trait_path))?;
        }
        Syntax::Constraint(target, equality, bounds) => write!(
            output,
            "constraint {target} {} {}",
            Optional(equality),
            list(bounds)
        )?,
        Syntax::Bound(relaxed, binders, value, constant) => {
            let prefix = if matches!(constant, crate::syntax::BoundConst::None) {
                ""
            } else {
                "const "
            };
            write!(
                output,
                "{prefix}bound {relaxed} {} {value}",
                list(binders.unwrap_or_default())
            )?;
        }
        Syntax::Where(binders, subject, bounds) => write!(
            output,
            "where {} {subject} {}",
            list(binders.unwrap_or_default()),
            list(bounds)
        )?,
        Syntax::Generic(_) | Syntax::FunctionType(_) | Syntax::Variant(_) | Syntax::UseTree(_) => {
            items::write_payload(output, source, arena, node.kind)?;
        }
        Syntax::TraitType(opaque, bounds) => {
            write!(output, "trait-type {opaque} {}", list(bounds))?;
        }
        Syntax::PreciseCapture(names) => write!(output, "precise-capture {}", list(names))?,
        Syntax::FieldDefinition(..) | Syntax::RestrictedFieldDefinition(..) => {
            let (name, vis, ty) = node.kind.field().unwrap();
            output.write_all(b"field-definition")?;
            quote(output, source, name)?;
            write!(output, " {} {ty}", items::Visible(vis))?;
        }
        Syntax::StructPattern(path, fields, rest) => {
            write!(output, "struct-pattern {path} {} {rest}", list(fields))?;
        }
        Syntax::PatternField(name, value) => {
            output.write_all(b"pattern-field")?;
            quote(output, source, Some(name))?;
            write!(output, " {value}")?;
        }
        Syntax::PatternRange(start, end, range) => write!(
            output,
            "pattern-range {} {} {}",
            Optional(start),
            Optional(end),
            range.inclusive()
        )?,
        Syntax::Receiver(mutable, lifetime) => {
            write!(output, "receiver {mutable}")?;
            quote(output, source, Some(lifetime))?;
        }
        Syntax::LayoutOffset(owner, path) => write!(output, "layout-offset {owner} {path}")?,
        Syntax::FieldRepresentation(owner, path) => {
            write!(output, "field-representation {owner} {path}")?;
        }
        Syntax::GenericMethodCall(receiver, method, args) => write!(
            output,
            "generic-method-call {receiver} {method} {}",
            list(args)
        )?,
        Syntax::Variadic => output.write_all(b"variadic")?,
    }
    output.write_all(b"\n")
}

fn quote(output: &mut impl Write, source: &Source, span: Option<Span>) -> io::Result<()> {
    let Some(span) = span else {
        return output.write_all(b" -");
    };
    output.write_all(b" \"")?;
    write_spelling(output, source.spelling(span).as_bytes())?;
    output.write_all(b"\"")
}

struct List<'a>(&'a Arena, crate::syntax::Children);

impl fmt::Display for List<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[")?;
        let mut children = self.0.children(self.1);
        if let Some(first) = children.next() {
            write!(f, "{first}")?;
            for child in children {
                write!(f, ",{child}")?;
            }
        }
        f.write_str("]")
    }
}

struct Optional(Option<NodeId>);

impl fmt::Display for Optional {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            Some(id) => id.fmt(f),
            None => f.write_str("-"),
        }
    }
}
