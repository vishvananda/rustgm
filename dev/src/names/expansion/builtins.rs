use crate::source::{Missing, output_index};
use std::path::PathBuf;

use crate::literal::{self, Literal, StringKind};
use crate::syntax::Children;

use super::{
    BUILTINS, Context, Environment, Error, ExpandResult, FileId, Graph, Location, MacroEvent,
    MacroSite, ModuleId, NodeId, NonZeroU32, Offset, Origin, OutputMarks, Path, ROOT, Result,
    Session, Site, Span, Syntax, Task, TokenKind, Work, load, parser,
};

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(super) enum Builtin {
    Cfg,
    Line,
    Column,
    File,
    ModulePath,
    Stringify,
    Concat,
    CompileError,
    Env,
    IncludeStr,
    IncludeBytes,
    Include,
    OptionEnv,
    ConcatBytes,
}

impl Builtin {
    const ALL: [Self; 14] = [
        Self::Cfg,
        Self::Line,
        Self::Column,
        Self::File,
        Self::ModulePath,
        Self::Stringify,
        Self::Concat,
        Self::CompileError,
        Self::Env,
        Self::IncludeStr,
        Self::IncludeBytes,
        Self::Include,
        Self::OptionEnv,
        Self::ConcatBytes,
    ];

    pub(super) const COUNT: usize = Self::ALL.len();

    pub(super) fn name(self) -> &'static str {
        match self {
            Self::OptionEnv => "option_env",
            Self::ConcatBytes => "concat_bytes",
            _ => BUILTINS[self as usize],
        }
    }

    pub(super) fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|builtin| builtin.name() == name)
    }

    pub(super) fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }
}

pub(super) fn crate_settings(graph: &Graph, explicit_name: Option<&str>) -> Result<(String, u32)> {
    let root = graph.modules.file(FileId::new(0));
    let metadata = root.expanded()?;
    let mut first_name = None;
    let mut limit = 128;
    if let Syntax::Attributed(first, end, _) = root.arena.node(metadata.root).kind {
        for attr in &root.arena.attributes[first as usize..end as usize] {
            let Some(bracket) = attr.bracket else {
                continue;
            };
            let mut parts = root.arena.forest.group_contents(bracket);
            let Some((_, path)) = parts.next() else {
                continue;
            };
            let word = root.source.spelling(path.span);
            if !matches!(word, "crate_name" | "recursion_limit") {
                continue;
            }
            let error = |message| Error::new(FileId::new(0), path.span.start, message);
            if !parts.eat(&root.source, TokenKind::Punctuation, "=") {
                return Err(error(if word == "crate_name" {
                    "crate_name requires a string literal"
                } else {
                    "recursion_limit requires a string literal"
                }));
            }
            let Some(token) = parts.next().and_then(|(_, token)| token.lexed()) else {
                return Err(error("expected string literal attribute value"));
            };
            let value = literal::decode(&root.source, token)
                .map_err(|error| Error::syntax(FileId::new(0), error))?;
            let Some(Literal::String(StringKind::Utf8, value)) =
                value.filter(|_| parts.next().is_none())
            else {
                return Err(error("expected string literal attribute value"));
            };
            let value =
                std::str::from_utf8(&value).map_err(|_| Missing("UTF-8 crate attribute"))?;
            if word == "crate_name" {
                validate_name(value, path.span.start)?;
                first_name.get_or_insert_with(|| (value.to_owned(), path.span.start));
            } else {
                limit = value
                    .parse()
                    .map_err(|_| error("recursion_limit requires an integer string"))?;
            }
        }
    }
    let name = if let Some(explicit) = explicit_name {
        validate_name(explicit, 0)?;
        if let Some((name, offset)) = first_name
            && explicit != name
        {
            return Err(Error::new(
                FileId::new(0),
                offset,
                "crate name disagrees with --crate-name",
            ));
        }
        explicit.to_owned()
    } else if let Some((name, _)) = first_name {
        name
    } else {
        let name = if metadata.requested == Path::new("<stdin>") {
            "rust_out".to_owned()
        } else {
            metadata
                .requested
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .replace('-', "_")
        };
        validate_name(&name, 0)?;
        name
    };
    Ok((name, limit))
}

fn validate_name(name: &str, offset: Offset) -> Result {
    if name.is_empty() || !name.chars().all(|ch| ch == '_' || ch.is_alphanumeric()) {
        return Err(Error::new(FileId::new(0), offset, "invalid crate name"));
    }
    Ok(())
}

pub(super) struct LineIndex {
    newlines: Vec<u32>,
    continuation_bytes: Vec<u32>,
}

impl LineIndex {
    pub(super) fn new(text: &str) -> Self {
        let mut newlines = Vec::new();
        let mut continuation_bytes = Vec::new();
        // Both callers pass a source slice bounded by its 32-bit physical end.
        for (index, byte) in (0..Offset::MAX).zip(text.bytes()) {
            if byte == b'\n' {
                newlines.push(index);
            }
            if byte & 0xc0 == 0x80 {
                continuation_bytes.push(index);
            }
        }
        Self {
            newlines,
            continuation_bytes,
        }
    }

    pub(super) fn at(&self, offset: Offset) -> std::result::Result<(u32, u32), Missing> {
        let lines = self.newlines.partition_point(|&newline| newline < offset);
        let start = if lines == 0 {
            0
        } else {
            self.newlines[lines - 1] + 1
        };
        let noninitial_end = self
            .continuation_bytes
            .partition_point(|&byte| byte < offset);
        let noninitial_start = self
            .continuation_bytes
            .partition_point(|&byte| byte < start);
        let continuation = noninitial_end - noninitial_start;
        let column = (offset - start) as usize - continuation;
        Ok((output_index(lines + 1)?, output_index(column + 1)?))
    }
}

enum Value {
    Boolean(bool),
    Uint(u32),
    String(String),
    Bytes(Vec<u8>),
    OptionalString(Option<String>),
}

impl Session<'_> {
    pub(super) fn builtin(
        &mut self,
        task: Task,
        context: Context,
        capture: u32,
        builtin: Builtin,
    ) -> ExpandResult<(NodeId, Vec<MacroEvent>)> {
        let file_id = task.site.file;
        let file = self.graph.modules.file(file_id);
        let capture = file.arena.captures[capture as usize].clone();
        let outer = file.arena.forest.nodes[capture.start as usize].span;
        let mut arguments = file.arena.forest.group_contents(capture.start);
        let value = match builtin {
            Builtin::Cfg => {
                let allowance = |offset| self.expansion.allows_atomic_at(file_id, offset);
                let (value, _) = self
                    .options
                    .expanded_argument(
                        &file.source,
                        &mut arguments,
                        outer.end - 1,
                        Some(crate::cfg::ExpansionFacts {
                            atomic: self.crate_atomic(),
                            allowance: Some(&allowance),
                            captured: Some(&self.opaque),
                        }),
                    )
                    .map_err(|error| self.diagnostic(file_id, error, Some(context)))?;
                if arguments.peek().is_some() {
                    return Err(self.error(
                        file_id,
                        arguments.offset(outer.end - 1),
                        "cfg requires one predicate",
                        Some(context),
                    ));
                }
                Value::Boolean(value)
            }
            Builtin::Line | Builtin::Column | Builtin::File | Builtin::ModulePath => {
                if arguments.peek().is_some() {
                    return Err(self.error(
                        file_id,
                        arguments.offset(outer.end - 1),
                        "location builtin takes no arguments",
                        Some(context),
                    ));
                }
                let cause = self.cause(context);
                let physical = self.graph.modules.file(cause.file);
                let metadata = physical
                    .expansion
                    .as_ref()
                    .ok_or(Missing("expansion state"))?;
                match builtin {
                    Builtin::Line | Builtin::Column => {
                        let source = physical.source.spelling(Span {
                            start: 0,
                            end: metadata.physical_end,
                        });
                        let index = self
                            .line_indices
                            .entry(metadata.physical_file(cause.file))
                            .or_insert_with(|| LineIndex::new(source));
                        let (line, column) = index.at(cause.offset)?;
                        Value::Uint(if builtin == Builtin::Line {
                            line
                        } else {
                            column
                        })
                    }
                    Builtin::File => Value::String(requested_name(
                        self.include_request_at(context, cause.file)
                            .unwrap_or(&metadata.requested),
                    )),
                    Builtin::ModulePath => Value::String(self.module_path(task.module)?),
                    _ => unreachable!(),
                }
            }
            Builtin::Stringify => {
                Value::String(self.stringify(file_id, context, capture.start + 1..capture.end)?)
            }
            _ => {
                return Err(self.error(
                    file_id,
                    outer.start,
                    "unsupported eager builtin",
                    Some(context),
                ));
            }
        };
        if !matches!(
            task.grammar,
            MacroSite::Expression | MacroSite::Statements | MacroSite::Pattern
        ) {
            return Err(self.error(
                file_id,
                outer.start,
                "builtin expansion is not allowed in this position",
                Some(context),
            ));
        }
        let call = &self.expansion.calls[context as usize - 1];
        let original = call.original;
        let root = self.install_value(file_id, task.grammar, context, original, value)?;
        Ok((root, Vec::new()))
    }

    fn cause(&self, mut context: Context) -> Location {
        loop {
            let call = &self.expansion.calls[context as usize - 1];
            let at = Location {
                file: call.site.file,
                offset: call.original.start,
            };
            let (physical, origin_context) = self.expansion.physical(at);
            if call.parent == 0 || origin_context == 0 {
                return physical;
            }
            context = origin_context;
        }
    }

    pub(super) fn module_path(&self, mut module: ModuleId) -> ExpandResult<String> {
        let crate_edition = self.graph.edition();
        let mut components = Vec::new();
        while module != ROOT {
            let record = self.graph.modules.get(module);
            let edition = record
                .declaration
                .and_then(|site| {
                    let file = self.graph.modules.file(site.file);
                    let Syntax::Item(id, _) = file.arena.node(site.node).kind else {
                        return None;
                    };
                    let span = file.arena.items.records[id.0 as usize].name?;
                    Some(file.source.token_edition(span.start))
                })
                .unwrap_or(crate_edition);
            components.push((self.graph.names.get(record.name), edition));
            module = record.parent.ok_or(Missing("enclosing module"))?;
        }
        let mut path = String::new();
        push_display_ident(&mut path, &self.crate_name, crate_edition);
        for (component, edition) in components.into_iter().rev() {
            path.push_str("::");
            push_display_ident(&mut path, component, edition);
        }
        Ok(path)
    }

    fn install_value(
        &mut self,
        file: FileId,
        grammar: MacroSite,
        context: Context,
        origin: Span,
        value: Value,
    ) -> ExpandResult<NodeId> {
        self.append(file, "\n", context)?;
        let spelling = match &value {
            Value::Boolean(value) => if *value { "true" } else { "false" }.to_owned(),
            Value::Uint(value) => format!("{value}u32"),
            Value::String(value) => format!("{value:?}"),
            Value::Bytes(value) => byte_spelling(value),
            Value::OptionalString(Some(value)) => format!("Some{{0:{value:?}}}"),
            Value::OptionalString(None) => "None".to_owned(),
        };
        let span = self.append(file, &spelling, context)?;
        self.expansion.origins[file.index()].push(Origin {
            span,
            file,
            source: origin,
            context: NonZeroU32::new(context),
            include: None,
        });
        self.expansion.calls[context as usize - 1].generated = span;
        let arena = &mut self.graph.modules.files[file.index()].arena;
        if let Value::OptionalString(value) = value {
            let name_span = Span {
                start: span.start,
                end: span.start + 4,
            };
            let constructor = arena.push(name_span, Syntax::Name);
            let present = value.is_some();
            let root = if let Some(value) = value {
                let text = arena
                    .literals
                    .push_string(StringKind::Utf8, value.as_bytes());
                let field = Span {
                    start: span.start + 5,
                    end: span.start + 6,
                };
                let text = arena.push(
                    Span {
                        start: field.end + 1,
                        end: span.end - 1,
                    },
                    Syntax::Literal(text),
                );
                let initializer = arena.push(
                    Span {
                        start: field.start,
                        end: span.end - 1,
                    },
                    Syntax::FieldInit(field, text),
                );
                let fields = arena.list(&[initializer]);
                arena.push(span, Syntax::Struct(constructor, fields, None))
            } else {
                constructor
            };
            let call = self.expansion.calls[context as usize - 1].site;
            let binding = if grammar != MacroSite::Statements && root == constructor {
                call
            } else {
                Site {
                    node: constructor,
                    ..call
                }
            };
            self.expansion.optional_environment.insert(binding, present);
            return Ok(if grammar == MacroSite::Statements {
                arena.push(span, Syntax::Expansion(Children::default(), Some(root)))
            } else {
                root
            });
        }
        let id = match value {
            Value::Boolean(value) => arena.literals.push_boolean(value),
            Value::Uint(value) => arena.literals.push_u32(value),
            Value::String(value) => arena
                .literals
                .push_string(StringKind::Utf8, value.as_bytes()),
            Value::Bytes(value) => arena.literals.push_string(StringKind::Bytes, &value),
            Value::OptionalString(_) => unreachable!(),
        };
        let root = arena.push(span, Syntax::Literal(id));
        if grammar == MacroSite::Statements {
            Ok(arena.push(span, Syntax::Expansion(Children::default(), Some(root))))
        } else {
            Ok(root)
        }
    }
}

pub(super) fn requested_name(path: &Path) -> String {
    if path == Path::new("<stdin>") {
        return "<anon>".into();
    }
    let mut normalized = PathBuf::new();
    normalized.extend(path.components());
    normalized.to_string_lossy().into_owned()
}

pub(super) struct Eager {
    pub(super) task: Task,
    path: NodeId,
    action: EagerAction,
    arguments: NodeId,
    pub(super) pending: usize,
    pub(super) retire: Vec<(NodeId, NodeId)>,
    pub(super) names: Vec<Site>,
    retained: Option<Box<RetainedOperands>>,
}

enum RetainedOperands {
    Format(super::format_macro::FormatOperands),
    Assembly(Vec<MacroEvent>),
}

impl RetainedOperands {
    fn events(&mut self) -> &mut Vec<MacroEvent> {
        match self {
            Self::Format(format) => &mut format.events,
            Self::Assembly(events) => events,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum EagerAction {
    Value(Builtin),
    Format(super::format_macro::FormatMode),
    Assembly,
    NakedAssembly,
    GlobalAssembly,
}

impl EagerAction {
    fn is_assembly(self) -> bool {
        matches!(
            self,
            Self::Assembly | Self::NakedAssembly | Self::GlobalAssembly
        )
    }
}

impl Builtin {
    pub(super) fn eager(self) -> bool {
        matches!(
            self,
            Self::Concat
                | Self::ConcatBytes
                | Self::CompileError
                | Self::Env
                | Self::OptionEnv
                | Self::IncludeStr
                | Self::IncludeBytes
                | Self::Include
        )
    }
}

impl Session<'_> {
    pub(super) fn begin_eager(
        &mut self,
        task: Task,
        context: Context,
        path: NodeId,
        capture: u32,
        action: EagerAction,
    ) -> ExpandResult<()> {
        if matches!(
            action,
            EagerAction::Value(Builtin::OptionEnv)
                | EagerAction::Format(_)
                | EagerAction::Assembly
                | EagerAction::NakedAssembly
        ) && !matches!(task.grammar, MacroSite::Expression | MacroSite::Statements)
        {
            let root = self.expansion.calls[context as usize - 1].original;
            let message = match action {
                EagerAction::Format(_) => "formatting macro requires an expression context",
                EagerAction::Assembly | EagerAction::NakedAssembly => {
                    "assembly macro requires an expression context"
                }
                _ => "option_env requires an expression context",
            };
            return Err(self.error(task.site.file, root.start, message, Some(context)));
        }
        if action == EagerAction::GlobalAssembly
            && !matches!(task.grammar, MacroSite::Items(parser::ItemOwner::Free))
        {
            let root = self.expansion.calls[context as usize - 1].original;
            return Err(self.error(
                task.site.file,
                root.start,
                "global assembly requires a free item context",
                Some(context),
            ));
        }
        let id = task.site.file;
        let atomic = self.crate_atomic();
        let expansion = &*self.expansion;
        let allowance = |offset| expansion.allows_atomic_at(id, offset);
        let file = &mut self.graph.modules.files[id.index()];
        let range = file.arena.captures[capture as usize].clone();
        let span = file.arena.forest.nodes[range.start as usize].span;
        let first = NodeId::new(file.arena.len());
        self.tokens.clear();
        self.tokens
            .extend(file.arena.forest.classified(range.start + 1..range.end));
        let result = parser::parse_expansion(
            &file.source,
            &mut self.tokens.iter().copied(),
            if action.is_assembly() {
                MacroSite::AssemblyArguments
            } else if matches!(action, EagerAction::Format(_)) {
                MacroSite::FormatArguments
            } else {
                MacroSite::EagerArguments
            },
            span,
            &mut file.arena,
            &mut self.parser,
            (
                self.options,
                &mut file.configuration,
                &self.opaque,
                crate::cfg::ExpansionFacts {
                    atomic,
                    allowance: Some(&allowance),
                    captured: Some(&self.opaque),
                },
            ),
        );
        let (arguments, events) =
            result.map_err(|error| self.diagnostic(id, error, Some(context)))?;
        let file = &self.graph.modules.files[id.index()];
        let (retire, mut retained) = if let EagerAction::Format(mode) = action {
            let Syntax::Expansion(args, _) = file.arena.node(arguments).kind else {
                unreachable!()
            };
            let Some(input) = super::format_macro::FormatOperands::new(file, mode, first, args)
            else {
                let message = if mode == super::format_macro::FormatMode::Assert {
                    "assertion macro requires a condition"
                } else {
                    "formatting macro requires a format string"
                };
                return Err(self.error(id, span.start, message, Some(context)));
            };
            (
                input.template,
                Some(Box::new(RetainedOperands::Format(input))),
            )
        } else if action.is_assembly() {
            let Syntax::AssemblyArguments(templates, ..) = file.arena.node(arguments).kind else {
                unreachable!()
            };
            let template = file
                .arena
                .children(templates)
                .next_back()
                .ok_or(Missing("assembly template"))?;
            (
                Some((first, template)),
                Some(Box::new(RetainedOperands::Assembly(Vec::new()))),
            )
        } else {
            (Some((first, NodeId::new(file.arena.len() - 1))), None)
        };
        let mut pending = 0;
        for event in events {
            if let Some(retained) = retained.as_mut()
                && !matches!(event, MacroEvent::Invocation(node, _)
                    if retire.is_some_and(|(first, last)| (first.index()..=last.index()).contains(&node.index())))
            {
                retained.events().push(event);
                continue;
            }
            if let MacroEvent::Invocation(node, grammar) = event
                && file.configuration.is_active(node)
            {
                let Syntax::Macro(path, _) = file.arena.node(node).kind else {
                    unreachable!();
                };
                pending += 1;
                self.ready.push_back(Work::Deferred(Task {
                    site: Site { file: id, node },
                    path,
                    module: task.module,
                    grammar,
                    parent: context,
                    depth: task.depth + 1,
                    waiting: NonZeroU32::new(context),
                    literal_metadata: false,
                    lexical: task.lexical,
                }));
            }
        }
        self.expansion.calls[context as usize - 1].parser_calls = 1;
        self.eager.insert(
            context,
            Eager {
                task,
                path,
                action,
                arguments,
                pending,
                retire: retire.into_iter().collect(),
                names: Vec::new(),
                retained,
            },
        );
        if pending == 0 {
            self.ready.push_back(Work::Resume(context));
        } else if action != EagerAction::Value(Builtin::Include) {
            let span = self.expansion.calls[context as usize - 1].original;
            self.name_barriers.insert(id, (span, context));
        }
        Ok(())
    }

    pub(super) fn finish_eager(&mut self, context: Context) -> ExpandResult<()> {
        let Eager {
            task,
            path,
            action,
            arguments,
            retire,
            names,
            retained,
            ..
        } = self
            .eager
            .remove(&context)
            .ok_or(Missing("pending eager invocation"))?;
        let id = task.site.file;
        let file = self.graph.modules.file(id);
        if action.is_assembly() {
            let RetainedOperands::Assembly(events) =
                *retained.ok_or(Missing("retained macro operands"))?
            else {
                return Err(Missing("retained assembly operands").into());
            };
            let output = self.assembly_output(task, context, arguments, action)?;
            self.retire_eager(id, retire);
            let marks = OutputMarks::new(self.graph.modules.file(id));
            return self.install_output(task, context, path, output, events, &marks);
        }
        let Syntax::Expansion(arguments, _) = file.arena.node(arguments).kind else {
            unreachable!()
        };
        let root = self.expansion.calls[context as usize - 1].original;
        if action == EagerAction::Value(Builtin::Include) {
            let mut args = file.arena.children(arguments);
            let first = args.next();
            let offset = first.map_or(0, |node| file.span(node).start);
            let name = first
                .and_then(|node| string_arg(file, node))
                .filter(|_| args.next().is_none())
                .ok_or_else(|| {
                    self.error(
                        id,
                        offset,
                        "builtin requires one string literal argument",
                        Some(context),
                    )
                })?;
            drop(args);
            return self.include_source(task, context, path, &name, offset, retire);
        }
        if let EagerAction::Format(mode) = action {
            let RetainedOperands::Format(format) =
                *retained.ok_or(Missing("retained macro operands"))?
            else {
                return Err(Missing("retained format operands").into());
            };
            let output = self.format_output(task, context, mode, arguments, &format)?;
            self.retire_eager(id, retire);
            let marks = OutputMarks::new(self.graph.modules.file(id));
            self.install_output(task, context, path, output, format.events, &marks)?;
            for site in names {
                self.intern_item_name(site);
            }
            return Ok(());
        }
        let EagerAction::Value(builtin) = action else {
            unreachable!()
        };
        let value = self.eager_value(task, context, builtin, arguments)?;
        if !matches!(
            task.grammar,
            MacroSite::Expression | MacroSite::Statements | MacroSite::Pattern
        ) {
            return Err(self.error(
                id,
                root.start,
                "builtin expansion is not allowed in this position",
                Some(context),
            ));
        }
        self.retire_eager(id, retire);
        let marks = OutputMarks::new(self.graph.modules.file(id));
        let output = self.install_value(id, task.grammar, context, root, value)?;
        self.install_output(task, context, path, output, Vec::new(), &marks)?;
        for site in names {
            self.intern_item_name(site);
        }
        Ok(())
    }

    fn retire_eager(&mut self, id: FileId, retire: Vec<(NodeId, NodeId)>) {
        let file = &mut self.graph.modules.files[id.index()];
        for (first, last) in retire {
            file.configuration.disable(file.arena.len(), first, last);
        }
    }

    fn eager_value(
        &mut self,
        task: Task,
        context: Context,
        builtin: Builtin,
        arguments: Children,
    ) -> ExpandResult<Value> {
        let id = task.site.file;
        let file = self.graph.modules.file(id);
        let call = self.expansion.calls[context as usize - 1].original;
        let mut args = file.arena.children(arguments);
        let lead = file
            .arena
            .children(arguments)
            .next()
            .map_or(0, |node| file.span(node).start);
        let error = |offset, message: &'static str| self.error(id, offset, message, Some(context));
        match builtin {
            Builtin::ConcatBytes => self
                .concat_bytes(task, context, arguments)
                .map(Value::Bytes),
            Builtin::Concat => {
                let mut value = String::new();
                for arg in args {
                    use std::fmt::Write as _;

                    let offset = file.span(arg).start;
                    let (arg, negate) = match file.arena.node(arg).kind {
                        Syntax::Unary(crate::syntax::UnaryOp::Negate, value) => (value, true),
                        _ => (arg, false),
                    };
                    let Syntax::Literal(id) = file.arena.node(arg).kind else {
                        return Err(error(offset, "concat requires literal arguments"));
                    };

                    file.arena.literals.with(&file.source, id, |literal| {
                        if negate {
                            if !matches!(literal, Literal::Integer(_) | Literal::Float { .. }) {
                                return Err(error(offset, "concat requires literal arguments"));
                            }
                            value.push('-');
                        }
                        match literal {
                            Literal::Integer(n) => write!(value, "{}", n.magnitude())
                                .map_err(|_| Missing("concatenated integer spelling"))?,
                            Literal::Float { decimal, .. } => value.push_str(decimal.spelling()),
                            Literal::Character(ch) => value.push(*ch),
                            Literal::Boolean(flag) => {
                                value.push_str(if *flag { "true" } else { "false" });
                            }
                            Literal::String(StringKind::Utf8, bytes) => {
                                value.push_str(
                                    std::str::from_utf8(bytes)
                                        .map_err(|_| Missing("UTF-8 string literal"))?,
                                );
                            }
                            _ => {
                                return Err(error(
                                    offset,
                                    "concat does not accept byte or C string literals",
                                ));
                            }
                        }
                        Ok(())
                    })?;
                }
                Ok(Value::String(value))
            }
            Builtin::CompileError => {
                let message = args.next().and_then(|node| string_arg(file, node));
                if let Some(message) = message
                    && args.next().is_none()
                {
                    let current = self.error(id, lead, message.clone(), Some(context));
                    if self
                        .expansion
                        .origin(Location {
                            file: id,
                            offset: lead,
                        })
                        .is_some()
                    {
                        let mut diagnostic = self.error(id, lead, message, None);
                        diagnostic.trace.insert(0, current.trace[0].clone());
                        Err(diagnostic)
                    } else {
                        Err(current)
                    }
                } else {
                    Err(error(lead, "builtin requires one string literal argument"))
                }
            }
            Builtin::OptionEnv => {
                let name = args
                    .next()
                    .and_then(|node| string_arg(file, node))
                    .filter(|_| args.next().is_none())
                    .ok_or_else(|| error(lead, "builtin requires one string literal argument"))?;
                let value = self
                    .environment
                    .entry(name.clone())
                    .or_insert_with(|| self.provider.environment(&name));
                match value {
                    Environment::Value(value) => Ok(Value::OptionalString(Some(value.clone()))),
                    Environment::Absent => Ok(Value::OptionalString(None)),
                    Environment::NonUnicode => Err(self.error(
                        id,
                        call.start,
                        format!("environment variable {name:?} is not Unicode"),
                        Some(context),
                    )),
                }
            }
            Builtin::Env => {
                let invalid = || error(lead, "env requires one or two string literal arguments");
                let name = args
                    .next()
                    .and_then(|node| string_arg(file, node))
                    .ok_or_else(invalid)?;
                let custom = args
                    .next()
                    .map(|node| string_arg(file, node).ok_or_else(invalid))
                    .transpose()?;
                if args.next().is_some() {
                    return Err(invalid());
                }
                let value = self
                    .environment
                    .entry(name.clone())
                    .or_insert_with(|| self.provider.environment(&name));
                match value {
                    Environment::Value(value) => Ok(Value::String(value.clone())),
                    Environment::Absent => Err(self.error(
                        id,
                        call.start,
                        custom.unwrap_or_else(|| {
                            format!("environment variable {name:?} is not defined")
                        }),
                        Some(context),
                    )),
                    Environment::NonUnicode => Err(self.error(
                        id,
                        call.start,
                        format!("environment variable {name:?} is not Unicode"),
                        Some(context),
                    )),
                }
            }
            Builtin::IncludeStr | Builtin::IncludeBytes => {
                let arg = args
                    .next()
                    .ok_or_else(|| error(lead, "builtin requires one string literal argument"))?;
                let name = string_arg(file, arg)
                    .filter(|_| args.next().is_none())
                    .ok_or_else(|| error(lead, "builtin requires one string literal argument"))?;
                let requested = self.resource_path(context, &name, lead)?;
                if !self.resources.contains_key(&requested) {
                    let bytes = self.provider.read_resource(&requested).map_err(|error| {
                        self.error(
                            id,
                            lead,
                            format!(
                                "reading included resource {}: {error}",
                                super::include::quoted_path(&requested)
                            ),
                            Some(context),
                        )
                    })?;
                    self.resources.insert(requested.clone(), bytes);
                }
                let bytes = &self.resources[&requested];
                if builtin == Builtin::IncludeStr {
                    let value = std::str::from_utf8(bytes).map_err(|_| {
                        self.error(id, lead, "included string is not UTF-8", Some(context))
                    })?;
                    Ok(Value::String(value.to_owned()))
                } else {
                    Ok(Value::Bytes(bytes.clone()))
                }
            }
            _ => unreachable!(),
        }
    }

    pub(super) fn resource_path(
        &self,
        context: Context,
        name: &str,
        offset: Offset,
    ) -> ExpandResult<PathBuf> {
        let path = Path::new(name);
        if path.is_absolute() {
            return Ok(path.components().collect());
        }
        let cause = self.cause(context);
        let file = self.graph.modules.file(cause.file);
        let path_base = self.include_request_at(context, cause.file).unwrap_or(
            &file
                .expansion
                .as_ref()
                .ok_or(Missing("expansion state"))?
                .requested,
        );
        if path_base == Path::new("<stdin>") {
            let file = self.expansion.calls[context as usize - 1].site.file;
            return Err(self.error(
                file,
                offset,
                "relative include path requires a source file",
                Some(context),
            ));
        }
        Ok(path_base
            .parent()
            .unwrap_or(Path::new(""))
            .join(path)
            .components()
            .collect())
    }
}

/// Format a path segment as `module_path!()` and `--test` descriptors print it
/// in rustc: prefix `r#` when the identifier is a keyword in `edition` and is a
/// valid raw identifier.
pub(super) fn push_display_ident(out: &mut String, name: &str, edition: crate::edition::Edition) {
    if !matches!(name, "_" | "crate" | "self" | "Self" | "super")
        && crate::identifier::is_keyword(name, edition)
    {
        out.push_str("r#");
    }
    out.push_str(name);
}

pub(super) fn string_arg(file: &load::File, node: NodeId) -> Option<String> {
    let Syntax::Literal(id) = file.arena.node(node).kind else {
        return None;
    };
    file.arena
        .literals
        .with(&file.source, id, |literal| match literal {
            Literal::String(StringKind::Utf8, bytes) => {
                std::str::from_utf8(bytes).ok().map(str::to_owned)
            }
            _ => None,
        })
}

fn byte_spelling(value: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut spelling = String::from("b\"");
    for &byte in value {
        match byte {
            b'\n' => spelling.push_str("\\n"),
            b'\r' => spelling.push_str("\\r"),
            b'\t' => spelling.push_str("\\t"),
            b'"' => spelling.push_str("\\\""),
            b'\\' => spelling.push_str("\\\\"),
            b' '..=b'~' => spelling.push(char::from(byte)),
            _ => {
                spelling.push_str("\\x");
                spelling.push(char::from(HEX[usize::from(byte >> 4)]));
                spelling.push(char::from(HEX[usize::from(byte & 15)]));
            }
        }
    }
    spelling.push('"');
    spelling
}
