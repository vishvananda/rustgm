use crate::lexer::Kind;
use crate::names::metadata::{Reader, WireResult, Writer};
use crate::syntax::configuration::Directive;
use crate::syntax::items::GenericKind;
use crate::token_tree::{Delimiter, Siblings, Tree, TreeId, TreeKind};

use super::super::declarations::generics::{Argument, ConstArgument};
use super::super::declarations::traits::Goal;
use super::super::store::{UNIT, array_length};
use super::super::terms::Terms;
use super::{
    Attributes, BodyAttribute, Checker, DefId, Error, ExpansionError, Graph, HashMap, ItemKind,
    Level, Levels, LintKind, Literal, Offset, Region, Result, Shape, Site, StringKind, Syntax,
    TypeId, Types, Warning, literal, store,
};

const MALFORMED: &str = "malformed on_unimplemented attribute";
const DUPLICATE: &str = "duplicate on_unimplemented option";
const FORMAT: &str = "on_unimplemented template names an unknown trait parameter";

pub(super) struct Contract {
    internal: bool,
    options: Options,
    conditional: Vec<(Vec<(usize, String)>, Options)>,
}

#[derive(Clone, Default)]
pub(in crate::names::types) struct Options {
    message: Option<Template>,
    label: Option<Template>,
    notes: Vec<Template>,
}

#[derive(Default)]
pub(in crate::names::types) struct MoveDiagnostics(HashMap<Site, Options>);

impl MoveDiagnostics {
    pub(in crate::names::types) fn attached(
        &self,
        graph: &Graph,
        types: &Types,
        ty: TypeId,
    ) -> bool {
        let Shape::Aggregate(def, ..) = types.get(ty) else {
            return false;
        };
        graph
            .def(def)
            .site
            .is_some_and(|site| self.0.contains_key(&site))
    }

    pub(in crate::names::types) fn render(
        &self,
        graph: &Graph,
        types: &Types,
        ty: TypeId,
        fallback: &str,
    ) -> Option<String> {
        let Shape::Aggregate(def, _, _, arguments) = types.get(ty) else {
            return None;
        };
        let declaration = graph.def(def);
        let options = self.0.get(&declaration.site?)?;
        let arguments = std::iter::once(graph.names.get(declaration.name).to_owned())
            .chain(
                types
                    .arguments
                    .get(arguments)
                    .iter()
                    .copied()
                    .map(|argument| describe_argument(graph, types, argument)),
            )
            .collect::<Vec<_>>();
        Some(options.render(options, &arguments, fallback))
    }
}

#[derive(Clone)]
struct Template(Vec<Part>);

#[derive(Clone)]
enum Part {
    Text(String),
    Argument(usize),
}

impl Attributes {
    pub(super) fn check_diagnostic_directive(
        &mut self,
        graph: &Graph,
        site: Site,
        levels: Levels,
        attr: BodyAttribute,
        kind: Directive,
        group: Option<TreeId>,
    ) -> Result<()> {
        let item = graph.item_kind_at(site);
        let (feature, valid_owner, placement, format) = match kind {
            Directive::Const => (
                "diagnostic_on_const",
                matches!(
                    item,
                    Some(ItemKind::Impl {
                        constant: false,
                        trait_path: Some(_),
                        ..
                    })
                ),
                "on_const requires a non-const trait implementation",
                "invalid on_const format literal",
            ),
            Directive::Move => (
                "diagnostic_on_move",
                matches!(
                    item,
                    Some(ItemKind::Struct(..) | ItemKind::Enum(..) | ItemKind::Union(..))
                ),
                "on_move requires a struct, enum or union definition",
                "invalid on_move format literal",
            ),
            Directive::UnmatchedArgs => (
                "diagnostic_on_unmatched_args",
                matches!(
                    item,
                    Some(ItemKind::MacroRules(_) | ItemKind::MacroDeclaration(..))
                ),
                "on_unmatched_args requires a macro definition",
                "invalid on_unmatched_args format literal",
            ),
        };
        if !graph.requests_feature(feature)
            && !graph
                .expansion
                .as_ref()
                .is_some_and(|expansion| expansion.permits_feature(site.file, attr.offset, feature))
        {
            return Ok(());
        }
        let lint = |this: &mut Self, kind, message| {
            this.lint(graph, site.file, attr.offset, kind, levels, message)
        };
        if attr.unsafe_wrapped {
            return Err(Self::diagnostic(
                graph,
                site.file,
                attr.offset,
                "diagnostic directive cannot use an unsafe attribute wrapper",
            ));
        }
        if !valid_owner {
            return lint(self, LintKind::MisplacedDiagnostic, placement);
        }
        let file = graph.modules.file(site.file);
        let names = match kind {
            Directive::Const => directive_parameters(graph, site, "Self"),
            Directive::Move => directive_parameters(graph, site, "This"),
            Directive::UnmatchedArgs => vec!["This"],
        };
        if let Some(group) = group {
            crate::syntax::configuration::validate_attribute_literal_group(
                &file.source,
                &file.arena.forest,
                group,
            )
            .map_err(|diagnostic| Error::new(site.file, diagnostic.offset, diagnostic.message))?;
        }
        let malformed = LintKind::MalformedDiagnostic;
        let Some(mut tokens) = group
            .map(|group| file.arena.forest.group_contents(group))
            .filter(|tokens| tokens.peek().is_some())
        else {
            return lint(
                self,
                malformed,
                "diagnostic directive requires a nonempty list",
            );
        };
        let mut seen = 0;
        let mut options = Options::default();
        while let Some((_, key)) = tokens.next() {
            let option = match file.source.spelling(key.span) {
                "message" => 1,
                "label" => 2,
                "note" => 0,
                _ => {
                    lint(self, malformed, "malformed diagnostic directive option")?;
                    while tokens.peek().is_some()
                        && !tokens.eat(&file.source, Kind::Punctuation, ",")
                    {
                        tokens.next();
                    }
                    continue;
                }
            };
            let Some(value) = read_value(&mut tokens, &file.source) else {
                return lint(self, malformed, "malformed diagnostic directive option");
            };
            if seen & option != 0 {
                lint(self, malformed, "duplicate diagnostic directive option")?;
            }
            seen |= option;
            let (template, valid) = Template::parse(&value, |name| {
                if name == "Self" && matches!(kind, Directive::Move) {
                    return Some(0);
                }
                names.iter().position(|&parameter| parameter == name)
            });
            if valid {
                match option {
                    1 => {
                        options.message.get_or_insert(template);
                    }
                    2 => {
                        options.label.get_or_insert(template);
                    }
                    _ => options.notes.push(template),
                }
            } else {
                lint(self, LintKind::MalformedDiagnosticFormat, format)?;
            }
            if tokens.peek().is_some() && !tokens.eat(&file.source, Kind::Punctuation, ",") {
                return lint(self, malformed, "malformed diagnostic directive option");
            }
        }
        match kind {
            Directive::Const => {
                self.const_diagnostics
                    .get_or_insert_with(Box::default)
                    .entry(site)
                    .or_insert(options);
            }
            Directive::Move => {
                self.move_diagnostics
                    .get_or_insert_with(Box::default)
                    .0
                    .entry(site)
                    .or_insert(options);
            }
            Directive::UnmatchedArgs => {}
        }
        Ok(())
    }

    pub(in crate::names::types) fn exported_trait_diagnostic(
        &self,
        site: Site,
    ) -> Option<&Options> {
        // Stable directives have no rustc-private conditional branches.
        let contract = self.trait_diagnostics.get(&site)?;
        (!contract.internal).then_some(&contract.options)
    }

    pub(super) fn trait_diagnostic(
        &mut self,
        graph: &Graph,
        site: Site,
        levels: Levels,
        (at, name): (Offset, Offset),
        internal: bool,
        group: Option<TreeId>,
    ) -> Result<()> {
        if internal && self.rustc_attrs.is_none() {
            self.rustc_attrs = Some(
                graph
                    .crate_features(graph.expanded_root_node()?)
                    .rustc_attrs,
            );
        }
        if internal && self.rustc_attrs == Some(false) {
            return Err(Self::diagnostic(
                graph,
                site.file,
                name,
                "rustc_on_unimplemented requires rustc_attrs",
            ));
        }
        let file = graph.modules.file(site.file);
        let names = directive_parameters(graph, site, "Self");
        let warn =
            |this: &mut Self, lint, message| this.lint(graph, site.file, at, lint, levels, message);
        let malformed = LintKind::MalformedDiagnostic;
        let Some(group) = group else {
            return warn(self, malformed, MALFORMED);
        };
        let mut tokens = file.arena.forest.group_contents(group);
        if tokens.peek().is_none() {
            return warn(self, malformed, MALFORMED);
        }
        let mut contract = Contract {
            internal,
            options: Options::default(),
            conditional: Vec::new(),
        };
        while let Some((_, key)) = tokens.next() {
            let key = file.source.spelling(key.span);
            if key == "on" && internal {
                let Some((id, group)) = tokens.next() else {
                    return warn(self, malformed, MALFORMED);
                };
                if !matches!(group.kind, TreeKind::Group(Delimiter::Paren)) {
                    return warn(self, malformed, MALFORMED);
                }
                let (conditions, options, issues) =
                    parse_branch(&mut tokens.children(id), &file.source, &names, internal);
                for (lint, message) in issues {
                    warn(self, lint, message)?;
                }
                if conditions.is_empty() {
                    warn(self, malformed, MALFORMED)?;
                } else {
                    contract.conditional.push((conditions, options));
                }
            } else if let Some(value) = read_value(&mut tokens, &file.source) {
                if let Some((lint, message)) = contract.options.add(key, &value, &names, internal) {
                    warn(self, lint, message)?;
                }
            } else {
                return warn(self, malformed, MALFORMED);
            }
            if tokens.peek().is_some() && !tokens.eat(&file.source, Kind::Punctuation, ",") {
                return warn(self, malformed, MALFORMED);
            }
        }
        if let Some(previous) = self.trait_diagnostics.get(&site) {
            if internal && previous.internal {
                let mut error = Self::diagnostic(
                    graph,
                    site.file,
                    at,
                    "multiple rustc_on_unimplemented contracts are not supported",
                );
                if levels[malformed as usize] != Level::Allow {
                    let warning = Warning {
                        lint: malformed,
                        diagnostic: Self::diagnostic(graph, site.file, at, DUPLICATE),
                    };
                    error = error.with_prior_warning(warning.to_string());
                }
                return Err(error);
            }
            if previous.internal || !internal {
                return Ok(());
            }
        }
        self.trait_diagnostics.insert(site, contract);
        Ok(())
    }
}

type Issues = Vec<(LintKind, &'static str)>;
type Conditions = Vec<(usize, String)>;

fn parse_branch(
    tokens: &mut Siblings<'_>,
    source: &crate::source::Source,
    names: &[&str],
    internal: bool,
) -> (Conditions, Options, Issues) {
    let mut conditions = Vec::new();
    let mut options = Options::default();
    let mut issues = Vec::new();
    while let Some((_, key)) = tokens.next() {
        let key = source.spelling(key.span);
        let Some(value) = read_value(tokens, source) else {
            issues.push((LintKind::MalformedDiagnostic, MALFORMED));
            break;
        };
        if let Some(index) = names.iter().position(|&name| name == key) {
            conditions.push((index, value));
        } else if let Some(issue) = options.add(key, &value, names, internal) {
            issues.push(issue);
        }
        if tokens.peek().is_some() && !tokens.eat(source, Kind::Punctuation, ",") {
            issues.push((LintKind::MalformedDiagnostic, MALFORMED));
            break;
        }
    }
    (conditions, options, issues)
}

fn read_value(tokens: &mut Siblings<'_>, source: &crate::source::Source) -> Option<String> {
    if !tokens.eat(source, Kind::Punctuation, "=") {
        return None;
    }
    let (_, tree) = tokens.next()?;
    string(source, tree)
}

fn directive_parameters<'a>(graph: &'a Graph, site: Site, subject: &'a str) -> Vec<&'a str> {
    let file = graph.modules.file(site.file);
    let Syntax::Item(id, _) = graph.syntax(site) else {
        unreachable!()
    };
    let item = &file.arena.items.records[id.0 as usize];
    let mut names = vec![subject];
    for node in file
        .arena
        .children(item.generics)
        .filter_map(|node| file.unwrap(node))
    {
        let Syntax::Generic(index) = file.arena.node(node).kind else {
            unreachable!();
        };
        let parameter = &file.arena.items.generics[index as usize];
        if !matches!(parameter.kind, GenericKind::Lifetime) {
            names.push(file.source.spelling(parameter.name));
        }
    }
    names
}

fn string(source: &crate::source::Source, tree: &Tree) -> Option<String> {
    match literal::decode(source, tree.lexed()?).ok()?? {
        Literal::String(StringKind::Utf8, message) => String::from_utf8(message.into_owned()).ok(),
        _ => None,
    }
}

impl Options {
    // Transport the checked placeholders, so a consumer need not parse
    // provider syntax or recover the names of its generic parameters.
    pub(in crate::names::types) fn write(&self, out: &mut Writer) -> WireResult<()> {
        for slot in [&self.message, &self.label] {
            out.byte(slot.is_some().into());
            if let Some(template) = slot {
                template.write(out)?;
            }
        }
        out.count(self.notes.len())?;
        for note in &self.notes {
            note.write(out)?;
        }
        Ok(())
    }

    pub(in crate::names::types) fn read(input: &mut Reader<'_>, arity: usize) -> WireResult<Self> {
        let mut slot = || {
            input
                .boolean()?
                .then(|| Template::read(input, arity))
                .transpose()
        };
        let message = slot()?;
        let label = slot()?;
        let notes = (0..input.count(4)?)
            .map(|_| Template::read(input, arity))
            .collect::<WireResult<_>>()?;
        Ok(Self {
            message,
            label,
            notes,
        })
    }

    fn render(&self, base: &Self, arguments: &[String], fallback: &str) -> String {
        let mut message = String::new();
        if let Some(template) = self.message.as_ref().or(base.message.as_ref()) {
            template.render(arguments, &mut message);
        } else {
            message.push_str(fallback);
        }
        if let Some(template) = self.label.as_ref().or(base.label.as_ref()) {
            message.push_str("\nlabel: ");
            template.render(arguments, &mut message);
        }
        let notes = if self.notes.is_empty() {
            &base.notes
        } else {
            &self.notes
        };
        for template in notes {
            message.push_str("\nnote: ");
            template.render(arguments, &mut message);
        }
        message
    }

    fn add(
        &mut self,
        key: &str,
        value: &str,
        names: &[&str],
        internal: bool,
    ) -> Option<(LintKind, &'static str)> {
        let slot = match key {
            "message" => Some(&mut self.message),
            "label" => Some(&mut self.label),
            "note" if !internal || self.notes.is_empty() => None,
            "note" => return Some((LintKind::MalformedDiagnostic, DUPLICATE)),
            _ => return Some((LintKind::MalformedDiagnostic, MALFORMED)),
        };
        if slot.as_ref().is_some_and(|slot| slot.is_some()) {
            return Some((LintKind::MalformedDiagnostic, DUPLICATE));
        }
        let (template, valid) = Template::parse(value, |argument| {
            names.iter().position(|&parameter| parameter == argument)
        });
        if let Some(slot) = slot {
            *slot = Some(template);
        } else {
            self.notes.push(template);
        }
        (!valid).then_some((LintKind::MalformedDiagnosticFormat, FORMAT))
    }
}

impl Template {
    fn write(&self, out: &mut Writer) -> WireResult<()> {
        out.count(self.0.len())?;
        for part in &self.0 {
            match part {
                Part::Text(text) => {
                    out.byte(0);
                    out.string(text)?;
                }
                Part::Argument(index) => {
                    out.byte(1);
                    out.count(*index)?;
                }
            }
        }
        Ok(())
    }

    fn read(input: &mut Reader<'_>, arity: usize) -> WireResult<Self> {
        let count = input.count(5)?;
        let mut parts = Vec::with_capacity(count);
        for _ in 0..count {
            parts.push(if input.boolean()? {
                let index = input.word()? as usize;
                if index >= arity {
                    return Err("invalid metadata trait diagnostic parameter");
                }
                Part::Argument(index)
            } else {
                Part::Text(input.string()?.to_owned())
            });
        }
        Ok(Self(parts))
    }

    fn parse(mut input: &str, argument: impl Fn(&str) -> Option<usize>) -> (Self, bool) {
        let mut parts = Vec::new();
        let mut text = String::new();
        let mut valid = true;
        while let Some(index) = input.find(['{', '}']) {
            let (prefix, tail) = input.split_at(index);
            text.push_str(prefix);
            if let Some(rest) = tail.strip_prefix("{{") {
                text.push('{');
                input = rest;
            } else if let Some(rest) = tail.strip_prefix("}}") {
                text.push('}');
                input = rest;
            } else if let Some((name, rest)) =
                tail.strip_prefix('{').and_then(|s| s.split_once('}'))
            {
                if let Some(index) = argument(name) {
                    if !text.is_empty() {
                        parts.push(Part::Text(std::mem::take(&mut text)));
                    }
                    parts.push(Part::Argument(index));
                } else {
                    valid = false;
                    text.push_str(&tail[..tail.len() - rest.len()]);
                }
                input = rest;
            } else {
                valid = false;
                text.push_str(tail);
                input = "";
            }
        }
        text.push_str(input);
        if !text.is_empty() {
            parts.push(Part::Text(text));
        }
        (Self(parts), valid)
    }

    fn render(&self, arguments: &[String], out: &mut String) {
        for part in &self.0 {
            match part {
                Part::Text(text) => out.push_str(text),
                Part::Argument(index) => out.push_str(&arguments[*index]),
            }
        }
    }
}

impl Checker<'_> {
    pub(in crate::names::types) fn trait_failure(
        &mut self,
        source: Site,
        goal: &Goal,
        terms: &mut Terms,
        fallback: &'static str,
    ) -> ExpansionError {
        let contract = self.attributes.as_ref().and_then(|attrs| {
            let trait_source = self.graph.def(goal.definition).site?;
            attrs.trait_diagnostics.get(&trait_source)
        });
        let Some(base) = contract.map(|local| &local.options).or_else(|| {
            self.typed
                .traits
                .diagnostics
                .as_ref()?
                .get(&goal.definition)
        }) else {
            return self.error(source, fallback);
        };
        let types = &mut self.typed.types;
        let mut arguments = Vec::with_capacity(goal.arguments.len() + 1);
        for argument in
            std::iter::once(Argument::Type(goal.subject)).chain(goal.arguments.iter().copied())
        {
            let mut text = String::new();
            match argument {
                Argument::Type(term) => {
                    if let Ok(Some(ty)) = terms.finish_known(types, term) {
                        type_name(self.graph, types, ty, &mut text, &mut 256, true);
                    } else {
                        text.push('_');
                    }
                }
                Argument::Const(value) => {
                    const_name(self.graph, types, terms.const_root(value), &mut text, true);
                }
            }
            arguments.push(text);
        }
        let selected = contract
            .into_iter()
            .flat_map(|local| &local.conditional)
            .find(|(conditions, _)| {
                conditions
                    .iter()
                    .all(|(index, value)| arguments[*index] == *value)
            })
            .map_or(base, |(_, options)| options);
        self.error(source, selected.render(base, &arguments, fallback))
    }

    pub(in crate::names::types) fn const_impl_failure(
        &self,
        source: Site,
        owner: DefId,
        subject: TypeId,
        captures: store::List,
        fallback: &'static str,
    ) -> ExpansionError {
        let options = self.attributes.as_ref().and_then(|attributes| {
            let site = self.graph.def(owner).site?;
            attributes.const_diagnostics.as_ref()?.get(&site)
        });
        let Some(options) = options else {
            return self.error(source, fallback);
        };
        let types = &self.typed.types;
        let arguments = std::iter::once(Argument::Type(subject.into()))
            .chain(types.arguments.get(captures).iter().copied())
            .map(|argument| describe_argument(self.graph, types, argument))
            .collect::<Vec<_>>();
        self.error(source, options.render(options, &arguments, fallback))
    }
}

fn describe_argument(graph: &Graph, types: &Types, argument: Argument) -> String {
    match argument {
        Argument::Type(term) => term
            .concrete()
            .map_or_else(|| "_".to_owned(), |ty| describe_type(graph, types, ty)),
        Argument::Const(value) => {
            let mut text = String::new();
            const_name(graph, types, value, &mut text, true);
            text
        }
    }
}

pub(in crate::names::types) fn describe_type(graph: &Graph, types: &Types, ty: TypeId) -> String {
    let mut text = String::new();
    type_name(graph, types, ty, &mut text, &mut 256, false);
    text
}

fn const_name(
    graph: &Graph,
    types: &Types,
    value: ConstArgument,
    out: &mut String,
    show_static: bool,
) {
    match value {
        ConstArgument::Parameter(def) => out.push_str(graph.names.get(graph.def(def).name)),
        ConstArgument::Infer(_) => out.push('_'),
        ConstArgument::Aggregate { ty, .. } | ConstArgument::Variant { ty, .. } => {
            type_name(graph, types, ty, out, &mut 128, show_static);
        }
        ConstArgument::Scalar { ty, bits } => {
            let bits = u128::from_ne_bytes(bits);
            match types.get(ty) {
                Shape::Primitive(store::Primitive::Bool) => {
                    out.push_str(if bits == 0 { "false" } else { "true" });
                }
                _ => out.push_str(&bits.to_string()),
            }
        }
    }
}

fn type_name(
    graph: &Graph,
    types: &Types,
    ty: TypeId,
    out: &mut String,
    budget: &mut u32,
    show_static: bool,
) {
    if *budget == 0 {
        out.push('_');
        return;
    }
    *budget -= 1;
    match types.get(ty) {
        Shape::Never => out.push('!'),
        Shape::Opaque(id, ..) => {
            out.push_str("opaque return of ");
            out.push_str(graph.names.get(graph.def(id.owner).name));
        }
        Shape::Object(_, bounds) => {
            use super::super::store::ObjectBound;
            out.push_str("dyn ");
            let names = types
                .object_bound_list(bounds)
                .iter()
                .filter_map(|bound| match *bound {
                    ObjectBound::Principal(def, _) | ObjectBound::Marker(def) => Some(def),
                    _ => None,
                });
            for (index, def) in names.enumerate() {
                if index != 0 {
                    out.push_str(" + ");
                }
                out.push_str(graph.names.get(graph.def(def).name));
            }
        }
        Shape::Primitive(primitive) => out.push_str(primitive.name()),
        Shape::Pattern(base, restriction) => {
            out.push('(');
            type_name(graph, types, base, out, budget, show_static);
            out.push_str(") is ");
            if types.describe_pattern(out, base, restriction).is_err() {
                out.push('_');
            }
        }
        Shape::Parameter(def, _)
        | Shape::Item(def, ..)
        | Shape::Projection(def, ..)
        | Shape::Foreign(def) => out.push_str(graph.names.get(graph.def(def).name)),
        Shape::Aggregate(def, _, _, args) => {
            out.push_str(graph.names.get(graph.def(def).name));
            let arguments = types.arguments.get(args);
            if !arguments.is_empty() {
                out.push('<');
                for (index, argument) in arguments.iter().enumerate() {
                    if index != 0 {
                        out.push_str(", ");
                    }
                    if *budget == 0 {
                        out.push('_');
                        break;
                    }
                    match *argument {
                        Argument::Type(ty) => {
                            if let Some(ty) = ty.concrete() {
                                type_name(graph, types, ty, out, budget, show_static);
                            } else {
                                out.push('_');
                            }
                        }
                        Argument::Const(value) => const_name(graph, types, value, out, show_static),
                    }
                }
                out.push('>');
            }
        }
        Shape::Reference(mutable, region, child) => {
            out.push('&');
            if show_static && region == Region::Static {
                out.push_str("'static ");
            }
            if mutable {
                out.push_str("mut ");
            }
            type_name(graph, types, child, out, budget, show_static);
        }
        Shape::Pointer(mutable, child) => {
            out.push_str(if mutable { "*mut " } else { "*const " });
            type_name(graph, types, child, out, budget, show_static);
        }
        Shape::Array(child, len) => {
            out.push('[');
            type_name(graph, types, child, out, budget, show_static);
            out.push_str("; ");
            out.push_str(&array_length(len).to_string());
            out.push(']');
        }
        Shape::DependentArray(child, def) => {
            out.push('[');
            type_name(graph, types, child, out, budget, show_static);
            out.push_str("; ");
            out.push_str(graph.names.get(graph.def(def).name));
            out.push(']');
        }
        Shape::Slice(child) => {
            out.push('[');
            type_name(graph, types, child, out, budget, show_static);
            out.push(']');
        }
        Shape::Tuple(items) => {
            out.push('(');
            type_names(
                graph,
                types,
                types.lists.get(items),
                out,
                budget,
                show_static,
            );
            if types.lists.get(items).len() == 1 {
                out.push(',');
            }
            out.push(')');
        }
        Shape::Function {
            parameters,
            result,
            unsafe_,
            ..
        } => {
            out.push_str(if unsafe_ { "unsafe fn(" } else { "fn(" });
            type_names(
                graph,
                types,
                types.lists.get(parameters),
                out,
                budget,
                show_static,
            );
            out.push(')');
            if result != UNIT {
                out.push_str(" -> ");
                type_name(graph, types, result, out, budget, show_static);
            }
        }
        Shape::Closure(..) => out.push_str("closure"),
        Shape::Future(..) => out.push_str("future"),
        Shape::Generator(..) => out.push_str("generator"),
        Shape::Coroutine(..) => out.push_str("coroutine"),
    }
}

fn type_names(
    graph: &Graph,
    types: &Types,
    items: &[TypeId],
    out: &mut String,
    budget: &mut u32,
    show_static: bool,
) {
    for (index, &item) in items.iter().enumerate() {
        if index != 0 {
            out.push_str(", ");
        }
        type_name(graph, types, item, out, budget, show_static);
        if *budget == 0 {
            break;
        }
    }
}
