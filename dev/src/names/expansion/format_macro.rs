use crate::source::Missing;
use std::fmt::Write;

use crate::literal::{Literal, StringKind, number::IntType};
use crate::syntax::{Arena, BinaryOp, BlockFlavor, Children, PatternFlavor, UnaryOp};

use super::super::source_bindings::Role;
use super::format_plan::{self, Descriptor, Encoding};
use super::{
    Context, ExpandResult, Expanded, FileId, HashMap, Location, MacroEvent, MacroSite, NameId,
    NodeId, NonZeroU32, Offset, Origin, Session, Span, Syntax, Task, load,
};

type BuildResult<T> = std::result::Result<T, crate::source::Diagnostic>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FormatMode {
    Arguments,
    ConstArguments,
    Newline,
    Assert,
}

impl FormatMode {
    pub(super) const ALL: [Self; 4] = [
        Self::Arguments,
        Self::ConstArguments,
        Self::Newline,
        Self::Assert,
    ];

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Arguments => "format_args",
            Self::ConstArguments => "const_format_args",
            Self::Newline => "format_args_nl",
            Self::Assert => "assert",
        }
    }
}

pub(super) struct FormatOperands {
    pub(super) template: Option<(NodeId, NodeId)>,
    pub(super) events: Vec<MacroEvent>,
    condition: Option<NodeId>,
    allow_capture: bool,
}

impl FormatOperands {
    pub(super) fn new(
        file: &load::File,
        mode: FormatMode,
        first: NodeId,
        args: Children,
    ) -> Option<Self> {
        let mut args = file.arena.children(args);
        let lead = args.next()?;
        let condition = (mode == FormatMode::Assert).then_some(lead);
        let template = if condition.is_some() {
            args.next()
                .map(|node| (NodeId::new(lead.index() + 1), node))
        } else {
            Some((first, lead))
        };
        Some(Self {
            template,
            events: Vec::new(),
            condition,
            allow_capture: template.is_some_and(|(_, node)| {
                matches!(
                    file.arena.node(ungroup(&file.arena, node)).kind,
                    Syntax::Literal(_)
                )
            }),
        })
    }
}

impl Session<'_> {
    pub(super) fn format_output(
        &mut self,
        task: Task,
        context: Context,
        mode: FormatMode,
        arguments: Children,
        input: &FormatOperands,
    ) -> ExpandResult<NodeId> {
        let id = task.site.file;
        let file = self.graph.modules.file(id);
        let (encoded, mut operands, template_span) = if let Some((_, template)) = input.template {
            let template = ungroup(&file.arena, template);
            let span = file.span(template);
            let literal_required = |session: &Self| {
                session.error(
                    id,
                    span.start,
                    "formatting macro requires a string literal",
                    Some(context),
                )
            };
            let Syntax::Literal(literal) = file.arena.node(template).kind else {
                return Err(literal_required(self));
            };
            let skip = 1 + usize::from(input.condition.is_some());
            let (operands, named) = self.format_arguments(id, context, arguments, skip)?;
            let file = self.graph.modules.file(id);
            let newline = mode == FormatMode::Newline;
            let encoded = file
                .arena
                .literals
                .with(&file.source, literal, |value| {
                    let Literal::String(StringKind::Utf8, text) = value else {
                        return None;
                    };
                    let text = std::str::from_utf8(text).ok()?;
                    let encoded = if operands.is_empty() && !text.contains(['{', '}']) {
                        if newline {
                            let mut line = String::with_capacity(text.len() + 1);
                            line.push_str(text);
                            line.push('\n');
                            Ok(Encoding::Literal(line))
                        } else {
                            Ok(Encoding::ExistingLiteral(literal))
                        }
                    } else {
                        // Bound the folded arguments by the size of the input.
                        // Repeated placeholders can reuse one runtime descriptor.
                        let mut remaining = operands.iter().fold(text.len(), |remaining, &node| {
                            let span = file.span(node);
                            remaining.saturating_add((span.end - span.start) as usize)
                        });
                        format_plan::encode(
                            text,
                            newline,
                            input.allow_capture,
                            operands.len(),
                            named,
                            &mut self.graph.names,
                            |index, output| {
                                operands.get(index as usize).is_some_and(|&node| {
                                    append_display_literal(file, node, output, &mut remaining)
                                })
                            },
                        )
                    };
                    Some(encoded)
                })
                .ok_or_else(|| literal_required(self))?
                .map_err(|error| {
                    // Decoded byte positions refer only to a literal from
                    // this invocation. A generated template (e.g. concat!)
                    // has no byte-for-byte correspondence with its caller.
                    let at = match error.site {
                        format_plan::FormatSite::Byte(index) if input.allow_capture => {
                            span.start
                                + crate::literal::utf8_spelling_offset(
                                    file.source.spelling(span),
                                    index,
                                )
                                .unwrap_or(0)
                        }
                        format_plan::FormatSite::Operand(index) => operands
                            .get(index)
                            .map_or(span.start, |&node| file.span(node).start),
                        _ => span.start,
                    };
                    self.error(id, at, error.message, Some(context))
                })?;
            (encoded, operands, span)
        } else {
            let span = file.span(input.condition.ok_or(Missing("assertion condition"))?);
            let text = format!("assertion failed: {}", file.source.spelling(span));
            (Encoding::Literal(text), Vec::new(), span)
        };
        if let Encoding::Template { captures, .. } = &encoded {
            for capture in captures {
                let span = self.append(id, capture, context)?;
                self.expansion.origins[id.index()].push(Origin {
                    span,
                    file: id,
                    source: template_span,
                    context: None,
                    include: None,
                });
                let node = self.graph.modules.files[id.index()]
                    .arena
                    .push(span, Syntax::Name);
                operands.push(node);
            }
        }
        let file = &mut self.graph.modules.files[id.index()];
        let start = file.source.len();
        let mut output = Output {
            id,
            file,
            roles: &mut self.expansion.language_names,
        };
        let (root, constructor) = (|| {
            let (call, inputs) = output.build(encoded, &mut operands)?;
            let constructor = inputs.map(|inputs| (output.file.span(call).start, inputs));
            let root = match input.condition {
                Some(condition) => output.assertion(condition, call)?,
                None => call,
            };
            Ok((root, constructor))
        })()
        .map_err(|error| self.diagnostic(id, error, Some(context)))?;
        let file = &mut self.graph.modules.files[id.index()];
        let span = Span {
            start,
            end: file.source.len(),
        };
        if let Some((constructor, inputs)) = constructor {
            self.expansion
                .format_constructors
                .insert((id, constructor), inputs);
        }
        let invocation = &mut self.expansion.calls[context as usize - 1];
        invocation.generated = span;
        self.expansion.origins[id.index()].push(Origin {
            span,
            file: id,
            source: invocation.original,
            context: NonZeroU32::new(context),
            include: None,
        });
        Ok(if task.grammar == MacroSite::Statements {
            file.arena
                .push(span, Syntax::Expansion(Children::default(), Some(root)))
        } else {
            root
        })
    }

    fn format_arguments(
        &mut self,
        id: FileId,
        context: Context,
        list: Children,
        skip: usize,
    ) -> ExpandResult<(Vec<NodeId>, HashMap<NameId, u16>)> {
        let file = self.graph.modules.file(id);
        let mut nodes = Vec::new();
        let mut named = HashMap::default();
        for node in file.arena.children(list).skip(skip) {
            let offset = file.span(node).start;
            let Ok(index) = u16::try_from(nodes.len()) else {
                return Err(self.error(id, offset, "too many format operands", Some(context)));
            };
            if let Syntax::Binary(op, name, value) = file.arena.node(node).kind
                && op.kind == BinaryOp::Assign
                && matches!(file.arena.node(name).kind, Syntax::Name)
            {
                let spelling = file.source.spelling(file.span(name));
                let name = self
                    .graph
                    .names
                    .intern(spelling.strip_prefix("r#").unwrap_or(spelling));
                if named.insert(name, index).is_some() {
                    return Err(self.error(
                        id,
                        offset,
                        "duplicate named formatting argument",
                        Some(context),
                    ));
                }
                nodes.push(value);
            } else if named.is_empty() {
                nodes.push(node);
            } else {
                return Err(self.error(
                    id,
                    offset,
                    "positional formatting argument follows a named argument",
                    Some(context),
                ));
            }
        }
        Ok((nodes, named))
    }
}

impl Expanded {
    pub(in crate::names) fn generated_format_span(&self, file: FileId, offset: Offset) -> bool {
        let (_, context) = self.physical(Location { file, offset });
        context
            .checked_sub(1)
            .and_then(|index| self.calls.get(index as usize))
            .is_some_and(|call| {
                call.site.file == file
                    && (call.generated.start..call.generated.end).contains(&offset)
                    && matches!(
                        self.source_builtin(call.selected),
                        Some(super::source_builtins::SourceBuiltin::Formatting(_))
                    )
            })
    }
}

fn ungroup(arena: &Arena, mut node: NodeId) -> NodeId {
    while let Syntax::Group(inner) = arena.node(node).kind {
        node = inner;
    }
    node
}

fn append_display_literal(
    file: &load::File,
    node: NodeId,
    output: &mut Option<String>,
    remaining: &mut usize,
) -> bool {
    let Syntax::Literal(literal) = file.arena.node(ungroup(&file.arena, node)).kind else {
        return false;
    };
    file.arena
        .literals
        .with(&file.source, literal, |literal| match literal {
            Literal::String(StringKind::Utf8, bytes) => {
                if let Some(text) = output {
                    if let Some(left) = remaining.checked_sub(bytes.len()) {
                        let Ok(value) = std::str::from_utf8(bytes) else {
                            return false;
                        };
                        text.push_str(value);
                        *remaining = left;
                    } else {
                        *output = None;
                    }
                }
                true
            }
            Literal::Integer(integer)
                if integer
                    .convert(integer.suffix.unwrap_or(IntType::I32), false)
                    .is_ok_and(|value| !value.overflow) =>
            {
                if let Some(text) = output {
                    let start = text.len();
                    if write!(text, "{}", integer.magnitude()).is_err() {
                        return false;
                    }
                    if let Some(left) = remaining.checked_sub(text.len() - start) {
                        *remaining = left;
                    } else {
                        *output = None;
                    }
                }
                true
            }
            _ => false,
        })
}

struct Output<'a> {
    id: FileId,
    file: &'a mut load::File,
    roles: &'a mut HashMap<(FileId, Offset), Role>,
}

impl Output<'_> {
    fn assertion(&mut self, condition: NodeId, message: NodeId) -> BuildResult<NodeId> {
        let span = self.file.source.append("panic_fmt")?;
        self.roles.insert((self.id, span.start), Role::PanicFmt);
        let arena = &mut self.file.arena;
        let callee = arena.push(span, Syntax::Name);
        let arguments = arena.list(&[message]);
        let call = arena.push(span, Syntax::Call(callee, arguments));
        let fail = arena.push(
            span,
            Syntax::Block(BlockFlavor::Plain, Children::default(), Some(call)),
        );
        let negated = arena.push(span, Syntax::Unary(UnaryOp::Not, condition));
        Ok(arena.push(span, Syntax::If(negated, fail, None)))
    }

    fn build(
        &mut self,
        encoding: Encoding,
        operands: &mut [NodeId],
    ) -> BuildResult<(NodeId, Option<Children>)> {
        let head = self.file.source.append("Arguments")?;
        self.roles
            .insert((self.id, head.start), Role::FormatArguments);
        match encoding {
            Encoding::ExistingLiteral(literal) => {
                let span = self.file.source.append("\"\"")?;
                let text = self.file.arena.push(span, Syntax::Literal(literal));
                self.call(head, "from_str", &[text])
                    .map(|call| (call, None))
            }
            Encoding::Literal(literal) => {
                let text = self.literal(StringKind::Utf8, literal.as_bytes())?;
                self.call(head, "from_str", &[text])
                    .map(|call| (call, None))
            }
            Encoding::Folded(literal) => {
                // Formatting with arguments remains non-const after folding.
                let text = self.literal(StringKind::Utf8, literal.as_bytes())?;
                self.call(head, "from_str_nonconst", &[text])
                    .map(|call| (call, None))
            }
            Encoding::Template {
                bytes,
                descriptors,
                static_operands,
                ..
            } => {
                let template = self.literal(StringKind::Bytes, &bytes)?;
                let (args, inputs) = self.argument_array(operands, &descriptors)?;
                let span = self.file.span(args);
                let args = self
                    .file
                    .arena
                    .push(span, Syntax::Unary(UnaryOp::Borrow, args));
                let args = if static_operands {
                    // Literal-only formatting can return static Arguments
                    // even if the repeated text was too large to fold.
                    self.file.arena.push(
                        span,
                        Syntax::Block(BlockFlavor::Const, Children::default(), Some(args)),
                    )
                } else {
                    args
                };
                self.call(head, "new", &[template, args])
                    .map(|call| (call, Some(inputs)))
            }
        }
    }

    fn literal(&mut self, kind: StringKind, value: &[u8]) -> BuildResult<NodeId> {
        // The literal table owns the bytes. This span anchors diagnostics without copying
        // an escaped spelling of the encoded template into the source buffer.
        let span = self
            .file
            .source
            .append(if matches!(kind, StringKind::Utf8) {
                "\"\""
            } else {
                "b\"\""
            })?;
        let literal = self.file.arena.literals.push_string(kind, value);
        Ok(self.file.arena.push(span, Syntax::Literal(literal)))
    }

    fn call(&mut self, head: Span, method: &str, operands: &[NodeId]) -> BuildResult<NodeId> {
        let member = self.file.source.append(method)?;
        let arena = &mut self.file.arena;
        let ty = arena.push(head, Syntax::Name);
        let name = arena.push(member, Syntax::Name);
        let callee = arena.push(member, Syntax::Qualified(ty, None, name));
        let operands = arena.list(operands);
        Ok(arena.push(member, Syntax::Call(callee, operands)))
    }

    fn argument_array(
        &mut self,
        operands: &mut [NodeId],
        descriptors: &[Descriptor],
    ) -> BuildResult<(NodeId, Children)> {
        let head = self.file.source.append("Argument")?;
        self.roles
            .insert((self.id, head.start), Role::FormatArgument);
        let shared = descriptors.len() > operands.len();
        let arena = &mut self.file.arena;
        for operand in operands.iter_mut() {
            *operand = arena.push(head, Syntax::Unary(UnaryOp::Borrow, *operand));
        }
        let inputs = arena.list(operands);
        let binding = if shared {
            Some(self.bind_operands(head, inputs, operands)?)
        } else {
            None
        };
        let mut calls = Vec::with_capacity(descriptors.len());
        for descriptor in descriptors {
            let value = operands[descriptor.operand as usize];
            calls.push(self.call(head, descriptor.formatter.constructor(), &[value])?);
        }
        let arena = &mut self.file.arena;
        let values = arena.list(&calls);
        let array = arena.push(head, Syntax::Array(values));
        let array = if let Some((tuple, pattern)) = binding {
            let arm = arena.push(head, Syntax::Arm(pattern, None, array));
            let arms = arena.list(&[arm]);
            arena.push(head, Syntax::Match(tuple, arms))
        } else {
            array
        };
        Ok((array, inputs))
    }

    fn bind_operands(
        &mut self,
        head: Span,
        inputs: Children,
        operands: &mut [NodeId],
    ) -> BuildResult<(NodeId, NodeId)> {
        let tuple = self.file.arena.push(head, Syntax::Tuple(inputs));
        let mut bindings = Vec::with_capacity(operands.len());
        for (index, operand) in operands.iter_mut().enumerate() {
            let name = self
                .file
                .source
                .append(&format!("__format_operand_{index}"))?;
            bindings.push(self.file.arena.push(
                name,
                Syntax::Binding {
                    mutable: false,
                    by_ref: false,
                    name,
                    subpattern: None,
                },
            ));
            *operand = self.file.arena.push(name, Syntax::Name);
        }
        let bindings = self.file.arena.list(&bindings);
        let pattern = self
            .file
            .arena
            .push(head, Syntax::Pattern(PatternFlavor::Tuple, None, bindings));
        Ok((tuple, pattern))
    }
}
