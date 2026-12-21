use crate::source::Missing;
use std::fmt::Write;
use std::ops::Range;

use crate::lexer::{Lexed, Lexer};
use crate::source::{Diagnostic, Source};
use crate::syntax::items::{GenericKind, Item};
use crate::token_tree::TreeId;

use super::source_builtins::SourceBuiltin;
use super::{
    Context, Event, ExpandResult, Expanded, FileId, Graph, HashMap, HashSet, Invocation, ItemKind,
    Location, MacroId, MacroKind, MacroSite, ModuleId, NameAttribute, NameId, Names, NodeId,
    NonZeroU32, Offset, Origin, OutputMarks, Session, Site, Snapshot, Span, Syntax, Task,
    TokenKind, Work, load, parser,
};

mod projection_bounds;
mod standard;
mod subject;
pub(super) use standard::Standard;
use subject::{Case, Field, Subject};

type Role = super::super::source_bindings::Role;

type RenderResult<T = ()> = std::result::Result<T, RenderError>;

enum RenderError {
    Source(&'static str),
    Invariant(Missing),
}

impl From<std::fmt::Error> for RenderError {
    fn from(_: std::fmt::Error) -> Self {
        Self::Invariant(Missing("formatted derive implementation"))
    }
}

impl From<Missing> for RenderError {
    fn from(error: Missing) -> Self {
        Self::Invariant(error)
    }
}

#[derive(Default)]
pub(super) struct Derives {
    attributes: HashMap<Site, Vec<DeriveAttribute>>,
    clone_roles: HashMap<Site, Role>,
    clone_member: Option<Site>,
    trivial_clone: bool,
    needed: Vec<Derive>,
    packed: HashSet<Site>,
    defaults: HashSet<Site>,
    non_exhaustive: HashSet<Site>,
}

struct Derive {
    site: Site,
    module: ModuleId,
    lexical: Snapshot,
    origin: (Context, u32),
    groups: Vec<DeriveAttribute>,
}

struct DeriveAttribute {
    group: TreeId,
    path_start: TreeId,
}

impl Derives {
    pub(super) fn attribute(&mut self, file: &load::File, site: Site, attr: NameAttribute) {
        match attr {
            NameAttribute::Derive { group, path_start } => {
                self.attributes
                    .entry(site)
                    .or_default()
                    .push(DeriveAttribute { group, path_start });
            }
            NameAttribute::DefaultVariant => {
                self.defaults.insert(site);
            }
            NameAttribute::Representation(Some(group))
                if file
                    .arena
                    .forest
                    .group_contents(group)
                    .any(|(_, tree)| file.source.spelling(tree.span) == "packed") =>
            {
                self.packed.insert(site);
            }
            NameAttribute::Api(crate::syntax::configuration::ApiAttribute::NonExhaustive, ..)
                if matches!(file.arena.node(site.node).kind, Syntax::Variant(_)) =>
            {
                self.non_exhaustive.insert(site);
            }
            NameAttribute::SourceLanguage { start, end, .. } if end == start + 1 => {
                match super::super::source_bindings::string_value(file, start).as_deref() {
                    Some("clone_fn") => {
                        self.clone_roles.insert(site, Role::CloneFn);
                    }
                    Some("trivial_clone") => {
                        self.clone_roles.insert(site, Role::TrivialClone);
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    pub(super) fn item(
        &mut self,
        site: Site,
        module: ModuleId,
        lexical: Snapshot,
        origin: (Context, u32),
    ) {
        // Only a declaration that survived configuration supplies a role.
        match self.clone_roles.remove(&site) {
            Some(Role::CloneFn) => {
                self.clone_member.get_or_insert(site);
            }
            Some(Role::TrivialClone) => self.trivial_clone = true,
            _ => {}
        }
        if let Some(groups) = self.attributes.remove(&site) {
            self.needed.push(Derive {
                site,
                module,
                lexical,
                origin,
                groups,
            });
        }
    }

    fn clone_method(&self, graph: &Graph) -> Option<String> {
        let site = self.clone_member?;
        let file = graph.modules.file(site.file);
        let Syntax::Item(id, _) = file.arena.node(site.node).kind else {
            return None;
        };
        Some(
            file.source
                .spelling(file.arena.items.records[id.0 as usize].name?)
                .to_owned(),
        )
    }
}

impl Session<'_> {
    pub(super) fn expand_derives_before_attribute(
        &mut self,
        task: Task,
        site: Site,
        preceding: &[TreeId],
    ) -> ExpandResult<()> {
        let Some(mut groups) = self.derives.attributes.remove(&site) else {
            return Ok(());
        };
        groups.retain(|attribute| preceding.contains(&attribute.group));
        if groups.is_empty() {
            return Ok(());
        }
        let work = std::mem::take(&mut self.work);
        let ready = std::mem::take(&mut self.ready);
        let result = self.expand_derive_batch(vec![Derive {
            site,
            module: task.module,
            lexical: task.lexical,
            origin: (task.parent, task.depth),
            groups,
        }]);
        self.work = work;
        self.ready = ready;
        result
    }

    pub(super) fn expand_derives(&mut self) -> ExpandResult<()> {
        if self.derives.clone_member.is_none() || !self.derives.trivial_clone {
            let mut method = None;
            for (&(site, _), &node) in &self.expansion.language_values {
                let file = self.graph.modules.file(site.file);
                match super::super::source_bindings::expanded_role(file, node) {
                    Some(Role::CloneFn) => {
                        method = Some(method.map_or(site, |old: Site| {
                            std::cmp::min_by_key(old, site, |s| (s.file, s.node.index()))
                        }));
                    }
                    Some(Role::TrivialClone) => self.derives.trivial_clone = true,
                    _ => {}
                }
            }
            self.derives.clone_member = self.derives.clone_member.or(method);
        }
        while !self.derives.needed.is_empty() {
            let batch = std::mem::take(&mut self.derives.needed);
            self.expand_derive_batch(batch)?;
        }
        Ok(())
    }

    fn expand_derive_batch(&mut self, batch: Vec<Derive>) -> ExpandResult<()> {
        let mut names = Vec::new();
        let mut paths = Vec::new();
        let mut requests = Vec::new();
        for derive in batch {
            let mut subject = None;
            let mut procedural_input = None;
            let source = self.graph.has_source_sysroot();
            let mut resolved = [false; 2];
            let mut derives_copy = false;
            for attribute in &derive.groups {
                let file = self.graph.modules.file(derive.site.file);
                let last = file.arena.forest.nodes[(attribute.group - 1) as usize].span;
                let word = file.source.spelling(last);
                let constant = word.strip_prefix("r#").unwrap_or(word) == "derive_const";
                let qualified = attribute.group != attribute.path_start + 1;
                if source && (qualified || !resolved[usize::from(constant)]) {
                    self.check_derive_attribute(
                        &derive,
                        attribute.path_start..attribute.group,
                        constant,
                        &mut names,
                    )?;
                }
                if !qualified {
                    resolved[usize::from(constant)] = true;
                }
                names.clear();
                derive_paths(
                    self.graph.modules.file(derive.site.file),
                    attribute.group,
                    &mut self.graph.names,
                    &mut names,
                    &mut paths,
                );
                for (span, path, absolute) in paths.drain(..) {
                    let selected =
                        self.derive_macro(derive.module, derive.lexical, &names[path], absolute);
                    derives_copy = derives_copy
                        || selected.is_some_and(|id| {
                            match self.expansion.records[id as usize].kind {
                                MacroKind::SourceBuiltin {
                                    builtin: SourceBuiltin::DeriveCopy,
                                    ..
                                } => true,
                                MacroKind::Imported(index) => matches!(
                                    self.imported_derive(index),
                                    Ok((Some(SourceBuiltin::DeriveCopy), _))
                                ),
                                _ => false,
                            }
                        });
                    requests.push((span, selected, constant, attribute.group));
                }
            }
            for (span, selected, constant, group) in requests.drain(..) {
                if let Some(selected) = selected
                    && matches!(
                        self.expansion.records[selected as usize].kind,
                        MacroKind::Procedural(_)
                    )
                {
                    if procedural_input
                        .as_ref()
                        .is_none_or(|(last, _)| *last != group)
                    {
                        procedural_input =
                            Some((group, self.procedural_derive_input(derive.site, group)?));
                    }
                    let input = &procedural_input
                        .as_ref()
                        .ok_or(Missing("procedural derive input"))?
                        .1;
                    let (parent, depth) = derive.origin;
                    self.append_procedural_derive(
                        Task {
                            site: derive.site,
                            path: derive.site.node,
                            module: derive.module,
                            grammar: MacroSite::Items(parser::ItemOwner::Free),
                            parent,
                            depth,
                            waiting: None,
                            literal_metadata: false,
                            lexical: derive.lexical,
                        },
                        selected,
                        span,
                        input,
                    )?;
                    continue;
                }
                if !source {
                    continue;
                }
                self.expand_derive(
                    &derive,
                    span,
                    selected,
                    (constant, derives_copy),
                    &mut subject,
                )?;
            }
        }
        Ok(())
    }

    fn check_derive_attribute(
        &mut self,
        derive: &Derive,
        path: Range<TreeId>,
        constant: bool,
        names: &mut Vec<NameId>,
    ) -> ExpandResult<()> {
        let attribute = if constant { "derive_const" } else { "derive" };
        let site = derive.site;
        let file = self.graph.modules.file(site.file);
        let first = file.arena.forest.nodes[path.start as usize].span;
        let qualified = path.end != path.start + 1;
        let offset = if qualified {
            first.start
        } else {
            file.span(site.node).start
        };
        if constant && !self.graph.requests_feature(attribute) {
            return Err(self.error(
                site.file,
                offset,
                "derive_const requires the derive_const feature",
                None,
            ));
        }
        let absolute = file.source.spelling(first) == "::";
        names.clear();
        for id in (path.start + u32::from(absolute)..path.end).step_by(2) {
            let word = file
                .source
                .spelling(file.arena.forest.nodes[id as usize].span);
            names.push(
                self.graph
                    .names
                    .intern(word.strip_prefix("r#").unwrap_or(word)),
            );
        }
        let selected = self
            .derive_macro(derive.module, derive.lexical, names, absolute)
            .or_else(|| {
                (!qualified)
                    .then(|| self.metadata_source_macro(attribute))
                    .flatten()
            });
        let builtin = selected.and_then(|id| match self.expansion.records[id as usize].kind {
            MacroKind::SourceBuiltin { builtin, .. } => Some(builtin),
            MacroKind::Imported(index) => self.imported_derive(index).ok()?.0,
            _ => None,
        });
        if builtin.is_some_and(|builtin| builtin.name() == attribute) {
            Ok(())
        } else {
            Err(self.error(site.file, offset, "unresolved derive attribute macro", None))
        }
    }

    fn expand_derive(
        &mut self,
        derive: &Derive,
        original: Span,
        selected: Option<MacroId>,
        (constant, derives_copy): (bool, bool),
        subject: &mut Option<Subject>,
    ) -> ExpandResult<()> {
        let site = derive.site;
        let fail =
            |session: &Self, message| session.error(site.file, original.start, message, None);
        let Some(selected) = selected else {
            return Err(fail(self, "unresolved derive macro"));
        };
        let (builtin, member, has_trivial_clone) =
            match self.expansion.records[selected as usize].kind {
                MacroKind::SourceBuiltin {
                    builtin: SourceBuiltin::DeriveClone,
                    ..
                } => (
                    Some(SourceBuiltin::DeriveClone),
                    self.derives.clone_method(self.graph),
                    self.derives.trivial_clone,
                ),
                MacroKind::SourceBuiltin { builtin, .. } => (Some(builtin), None, false),
                MacroKind::Imported(index) => {
                    let (builtin, member) = self
                        .imported_derive(index)
                        .map_err(|message| fail(self, message))?;
                    let trivial = matches!(builtin, Some(SourceBuiltin::DeriveClone))
                        && self.imported_has_role(index, Role::TrivialClone);
                    (builtin, member.map(str::to_owned), trivial)
                }
                _ => (None, None, false),
            };
        let file = self.graph.modules.file(site.file);
        let Syntax::Item(id, _) = file.arena.node(site.node).kind else {
            unreachable!()
        };
        let item = &file.arena.items.records[id.0 as usize];
        let render_error = |session: &Self, error| match error {
            RenderError::Source(message) => fail(session, message),
            RenderError::Invariant(missing) => missing.into(),
        };
        if let Some(kind) = builtin.and_then(SourceBuiltin::standard_derive) {
            if matches!(item.kind, ItemKind::Union(..)) {
                return Err(fail(self, "this derive does not support unions"));
            }
            if !matches!(item.kind, ItemKind::Struct(..) | ItemKind::Enum(..)) {
                return Err(fail(self, "builtin derive requires a struct or enum"));
            }
            let subject = Subject::cached(
                subject,
                file,
                item,
                self.derives.packed.contains(&site),
                &mut self.graph.names,
            )?;
            let has_discriminant = match self.expansion.records[selected as usize].kind {
                MacroKind::Imported(index) if matches!(item.kind, ItemKind::Enum(_)) => {
                    let key = self.expansion.imported_definitions[index as usize].key;
                    self.imported.paths.has_discriminant_value(key.krate)
                }
                _ => false,
            };
            let generated = kind
                .implementation(
                    file,
                    item,
                    site,
                    subject,
                    &self.derives,
                    (constant, has_discriminant),
                )
                .map_err(|error| render_error(self, error))?;
            return self.parse_derive(derive, selected, original, generated);
        }
        let role = match builtin {
            Some(SourceBuiltin::DeriveClone) => Role::Clone,
            Some(SourceBuiltin::DeriveCopy) => Role::Copy,
            _ => return Err(fail(self, "macro is not a builtin derive")),
        };
        let clone_method = if role == Role::Clone {
            Some(member.ok_or_else(|| {
                fail(
                    self,
                    "builtin Clone derive requires the clone function role",
                )
            })?)
        } else {
            None
        };
        if !matches!(
            item.kind,
            ItemKind::Struct(..) | ItemKind::Enum(..) | ItemKind::Union(..)
        ) {
            return Err(fail(
                self,
                "builtin derive requires a struct, enum, or union",
            ));
        }
        let copy_body = clone_method.is_some()
            && derives_copy
            && file
                .arena
                .children(item.generics)
                .filter_map(|node| file.unwrap(node))
                .all(|node| {
                    let Syntax::Generic(id) = file.arena.node(node).kind else {
                        unreachable!()
                    };
                    !matches!(
                        file.arena.items.generics[id as usize].kind,
                        GenericKind::Type
                    )
                });
        let subject = Subject::cached(
            subject,
            file,
            item,
            self.derives.packed.contains(&site),
            &mut self.graph.names,
        )?;
        if clone_method.is_some() && !copy_body && self.graph.source_provider() {
            subject
                .check_clone_fields(file)
                .map_err(|message| fail(self, message))?;
        }
        let body = if copy_body {
            CloneBody::Copy {
                trivial: has_trivial_clone,
            }
        } else if clone_method.is_some() && self.derives.packed.contains(&site) {
            CloneBody::Packed
        } else {
            CloneBody::Fields
        };
        let generated = implementation(
            file,
            item,
            role,
            clone_method.as_deref(),
            (constant, body),
            subject,
        )
        .map_err(|error| render_error(self, error))?;
        self.parse_derive(derive, selected, original, generated)
    }

    fn parse_derive(
        &mut self,
        derive: &Derive,
        selected: MacroId,
        original: Span,
        generated: Implementation,
    ) -> ExpandResult<()> {
        self.parse_generated_items(
            (derive.site, derive.module, derive.lexical),
            selected,
            original,
            generated,
        )
    }

    pub(super) fn parse_generated_items(
        &mut self,
        (site, module, lexical): (Site, ModuleId, Snapshot),
        selected: MacroId,
        original: Span,
        generated: Implementation,
    ) -> ExpandResult<()> {
        let context = self.expansion.next_context()?;
        let parent = self
            .expansion
            .physical(Location {
                file: site.file,
                offset: original.start,
            })
            .1;
        self.expansion.calls.push(Invocation {
            parent,
            selected,
            site,
            original,
            generated: original,
            rule: None,
            parser_calls: 0,
        });
        let span = self.append(site.file, &generated.text, context)?;
        for (offset, role) in generated.roles {
            let position = span
                .start
                .checked_add(Offset::try_from(offset)?)
                .ok_or(Missing("derived language name offset"))?;
            self.expansion
                .language_names
                .insert((site.file, position), role);
        }
        self.expansion.calls[context as usize - 1].generated = span;
        self.expansion.origins[site.file.index()].push(Origin {
            span,
            file: site.file,
            source: original,
            context: NonZeroU32::new(context),
            include: None,
        });
        let file = self.graph.modules.file(site.file);
        let mut lexer = Lexer::from_offset(&file.source, span.start);
        let mut roots = generated.roots.into_iter().peekable();
        let mut copied = generated.copied_roots.into_iter().peekable();
        let mut copied_roots = Vec::new();
        self.tokens.clear();
        while let Some(mut token) = lexer
            .next_significant()
            .map_err(|error| self.diagnostic(site.file, error, Some(context)))?
        {
            let relative = (token.token.span.start - span.start) as usize;
            if roots.next_if_eq(&relative).is_some() {
                token.token.kind = TokenKind::CrateRoot;
            }
            // Entries before this token spelled `$crate` inside a literal.
            while let Some((output, source)) = copied.next_if(|&(output, _)| output <= relative) {
                if output == relative {
                    join_copied_root(
                        self.expansion,
                        (site.file, &file.source),
                        (&mut lexer, &mut token),
                        source,
                        &mut copied_roots,
                    )
                    .map_err(|error| self.diagnostic(site.file, error, Some(context)))?;
                }
            }
            if generated.private_names
                && token.token.kind == TokenKind::Punctuation
                && file.source.spelling(token.token.span) == "$"
            {
                // Only generated code can introduce this spelling as an identifier.
                let name = lexer
                    .next_significant()
                    .map_err(|error| self.diagnostic(site.file, error, Some(context)))?
                    .ok_or(Missing("generated identifier"))?;
                if name.token.kind != TokenKind::Identifier
                    || token.token.span.end != name.token.span.start
                {
                    return Err(Missing("identifier adjacent to generated dollar sign").into());
                }
                let start = token.token.span.start;
                token = name;
                token.token.span.start = start;
            }
            self.tokens.push(token);
        }
        let marks = OutputMarks::new(file);
        let task = Task {
            site,
            path: site.node,
            module,
            grammar: MacroSite::Items(parser::ItemOwner::Free),
            parent,
            depth: 0,
            waiting: None,
            literal_metadata: false,
            lexical,
        };
        let (root, events) = self.parse_output(task, context, span)?;
        let file = self.graph.modules.file(site.file);
        let Syntax::Expansion(items, None) = file.arena.node(root).kind else {
            unreachable!()
        };
        self.expansion
            .derived_items
            .entry(site)
            .or_default()
            .extend(file.arena.children(items));
        let expansion = &*self.expansion;
        self.graph.names.intern("crate");
        self.graph.modules.files[site.file.index()].intern_appended(
            &mut self.graph.names,
            |_| false,
            |span| match copied_roots.binary_search_by_key(&span.start, |&(start, _)| start) {
                Ok(index) => copied_roots[index].1,
                Err(_) => expansion.imported_root(site.file, span),
            },
        );
        self.index_attributes(site.file, marks.name_attributes)?;
        for event in events.into_iter().rev() {
            self.work.push(Work::Event(Event {
                file: site.file,
                context,
                depth: 1,
                action: event,
                waiting: None,
                literal_metadata: false,
            }));
        }
        let previous = std::mem::replace(&mut self.modules, vec![module]);
        let result = self.walk();
        self.modules = previous;
        result
    }
}

/// Item text copied into a derive spells `$crate` as `$` then `crate`. When
/// the copy came from a macro's output, join them into one root token and
/// record the crate that root names: the macro's crate, or `None` for this one.
fn join_copied_root(
    expansion: &Expanded,
    (file, text): (FileId, &Source),
    (lexer, token): (&mut Lexer, &mut Lexed),
    source: Offset,
    roots: &mut Vec<(Offset, Option<NameId>)>,
) -> Result<(), Diagnostic> {
    if token.token.kind != TokenKind::Punctuation
        || text.spelling(token.token.span) != "$"
        || expansion
            .physical(Location {
                file,
                offset: source,
            })
            .1
            == 0
    {
        return Ok(());
    }
    let mut next = lexer.clone();
    let Some(name) = next.next_significant()? else {
        return Ok(());
    };
    if name.token.kind != TokenKind::Identifier
        || name.token.span.start != token.token.span.end
        || text.spelling(name.token.span) != "crate"
    {
        return Ok(());
    }
    *lexer = next;
    let span = Span {
        start: token.token.span.start,
        end: name.token.span.end,
    };
    token.token.kind = TokenKind::CrateRoot;
    token.token.span = span;
    token.suffix_start = name.suffix_start;
    let original = Span {
        start: source,
        end: source + (span.end - span.start),
    };
    roots.push((span.start, expansion.imported_root(file, original)));
    Ok(())
}

pub(super) fn derive_paths(
    file: &load::File,
    group: TreeId,
    names: &mut Names,
    segments: &mut Vec<NameId>,
    paths: &mut Vec<(Span, Range<usize>, bool)>,
) {
    let mut start = 0;
    let mut span = None::<Span>;
    let mut absolute = false;
    for (_, tree) in file.arena.forest.group_contents(group) {
        let word = file.source.spelling(tree.span);
        match word {
            "," => {
                if let Some(span) = span.take() {
                    paths.push((span, start..segments.len(), absolute));
                    start = segments.len();
                }
                absolute = false;
            }
            "::" if span.is_none() => {
                absolute = true;
                span = Some(tree.span);
            }
            "::" => {}
            _ => {
                segments.push(names.intern(word.strip_prefix("r#").unwrap_or(word)));
                span.get_or_insert(tree.span).end = tree.span.end;
            }
        }
    }
    if let Some(span) = span {
        paths.push((span, start..segments.len(), absolute));
    }
}

pub(super) struct Implementation {
    text: String,
    roles: Vec<(usize, Role)>,
    roots: Vec<usize>,
    // Where copied item text spells `$crate`, paired with the source offset
    // it was copied from: the root keeps the crate of the macro that wrote it.
    copied_roots: Vec<(usize, Offset)>,
    private_names: bool,
}

impl Implementation {
    pub(super) fn with_private_names(text: String) -> Self {
        Self {
            text,
            private_names: true,
            ..Self::new()
        }
    }

    fn new() -> Self {
        Self {
            text: String::new(),
            roles: Vec::new(),
            roots: Vec::new(),
            copied_roots: Vec::new(),
            private_names: false,
        }
    }

    fn copy(&mut self, file: &load::File, span: Span) -> RenderResult {
        let text = file.source.spelling(span);
        for (index, _) in text.match_indices("$crate") {
            let offset = Offset::try_from(index).map_err(|_| Missing("copied crate root"))?;
            self.copied_roots
                .push((self.text.len() + index, span.start + offset));
        }
        self.text.push_str(text);
        Ok(())
    }

    fn library(&mut self, path: &str) {
        self.roots.push(self.text.len());
        self.text.push_str("crate::");
        self.text.push_str(path);
    }
    fn role(&mut self, role: Role) {
        self.roles.push((self.text.len(), role));
        self.text.push_str(match role {
            Role::Clone => "Clone",
            Role::Copy => "Copy",
            Role::TrivialClone => "TrivialClone",
            Role::Sized => "Sized",
            Role::StructuralPartialEq => "StructuralPartialEq",
            Role::ConstParamTy => "ConstParamTy_",
            _ => unreachable!(),
        });
    }
}

enum CloneBody {
    Fields,
    Packed,
    Copy { trivial: bool },
}

enum Header {
    Bounded,
    Unbounded,
    UnsafeMarker,
}

fn implementation(
    file: &load::File,
    item: &Item,
    role: Role,
    clone: Option<&str>,
    (constant, body): (bool, CloneBody),
    subject: &Subject,
) -> RenderResult<Implementation> {
    let copy_body = matches!(body, CloneBody::Copy { .. });
    let packed = matches!(body, CloneBody::Packed);
    let name = file.source.spelling(subject.name);
    let mut implementation = Implementation::new();
    implementation.header(
        file,
        item,
        |output, _| {
            output.role(Role::Sized);
            output.text.push_str(" + ");
            if constant && !copy_body {
                output.text.push_str("[const] ");
            }
            output.role(if copy_body { Role::Copy } else { role });
            if packed {
                output.text.push_str(" + ");
                output.role(Role::Copy);
            }
            Ok(())
        },
        |output| {
            output.role(role);
            Ok(())
        },
        (Header::Bounded, constant),
        subject,
    )?;
    let text = &mut implementation.text;
    if let Some(method) = clone {
        write!(text, "#[inline]\nfn {method}(&self) -> Self {{")?;
        if copy_body || matches!(item.kind, ItemKind::Union(..)) {
            text.push_str("*self");
        } else if packed && matches!(item.kind, ItemKind::Struct(..)) {
            let case = subject
                .cases
                .first()
                .ok_or(Missing("packed derive subject"))?;
            packed_clone(
                file,
                case,
                subject.fields(case),
                name,
                method,
                &mut implementation,
            )?;
        } else if subject.cases.is_empty() {
            text.push_str("match *self {}");
        } else {
            text.push_str("match self {");
            for case in &subject.cases {
                let path;
                let spelling = if subject.enum_ {
                    path = format!("{name}::{}", file.source.spelling(case.name));
                    &path
                } else {
                    name
                };
                clone_arm(
                    file,
                    case,
                    subject.fields(case),
                    spelling,
                    method,
                    &mut implementation,
                )?;
            }
            implementation.text.push('}');
        }
        implementation.text.push('}');
    }
    implementation.text.push('}');
    // Only the generated `*self` body makes this marker sound. A manual
    // Clone or a field-by-field clone can have observable side effects.
    if matches!(body, CloneBody::Copy { trivial: true }) {
        implementation.header(
            file,
            item,
            |_, _| Ok(()),
            |output| {
                output.role(Role::TrivialClone);
                Ok(())
            },
            (Header::UnsafeMarker, constant),
            subject,
        )?;
        implementation.text.push('}');
    }
    Ok(implementation)
}

fn packed_clone(
    file: &load::File,
    case: &Case,
    fields: &[Field],
    name: &str,
    method: &str,
    output: &mut Implementation,
) -> RenderResult {
    output.text.push_str(name);
    let Some((open, close)) = standard::delimiters(case.shape) else {
        return Ok(());
    };
    output.text.push(open);
    for (index, field) in fields.iter().enumerate() {
        let name = field.name.map(|name| file.source.spelling(name));
        if let Some(name) = name {
            write!(output.text, "{name}:")?;
        }
        output.role(Role::Clone);
        write!(output.text, "::{method}(&{{self.")?;
        if let Some(name) = name {
            output.text.push_str(name);
        } else {
            write!(output.text, "{index}")?;
        }
        output.text.push_str("}),");
    }
    output.text.push(close);
    Ok(())
}

impl Implementation {
    fn header(
        &mut self,
        file: &load::File,
        item: &Item,
        extra_bounds: impl Fn(&mut Self, Span) -> RenderResult,
        trait_name: impl Fn(&mut Self) -> RenderResult,
        (header, constant): (Header, bool),
        subject: &Subject,
    ) -> RenderResult {
        let arena = &file.arena;
        let name = file.source.spelling(subject.name);
        self.text.push_str("\n#[automatically_derived]\n");
        if constant {
            self.text.push_str("const ");
        }
        let bound_types = matches!(header, Header::Bounded);
        if matches!(header, Header::UnsafeMarker) {
            self.text.push_str("unsafe ");
        }
        self.text.push_str("impl");
        let generics = arena.children(item.generics).filter_map(|node| {
            let Syntax::Generic(id) = arena.node(file.unwrap(node)?).kind else {
                unreachable!()
            };
            Some(&arena.items.generics[id as usize])
        });
        let mut arguments = String::new();
        for parameter in generics {
            let identifier = file.source.spelling(parameter.name);
            self.text.push(if arguments.is_empty() { '<' } else { ',' });
            if matches!(parameter.kind, GenericKind::Const) {
                write!(self.text, "const {identifier}:")?;
                let ty = parameter.ty.ok_or(Missing("const parameter type"))?;
                self.copy(file, file.span(ty))?;
            } else {
                let mut bounds = arena.children(parameter.bounds).peekable();
                self.text.push_str(identifier);
                let requires_derive = bound_types && matches!(parameter.kind, GenericKind::Type);
                if requires_derive || bounds.peek().is_some() {
                    self.text.push(':');
                    for bound in bounds {
                        self.copy(file, file.span(bound))?;
                        self.text.push_str(" + ");
                    }
                    if requires_derive {
                        extra_bounds(self, parameter.name)?;
                    } else {
                        self.text.truncate(self.text.len() - 3);
                    }
                }
            }
            arguments.push(if arguments.is_empty() { '<' } else { ',' });
            arguments.push_str(identifier);
        }
        if !arguments.is_empty() {
            arguments.push('>');
            self.text.push('>');
        }
        self.text.push(' ');
        trait_name(self)?;
        write!(self.text, " for {name}{arguments}")?;
        for (index, node) in arena.children(item.where_clause).enumerate() {
            self.text.push_str(if index == 0 { " where " } else { "," });
            self.copy(file, file.span(node))?;
        }
        if bound_types {
            let mut first = arena.children(item.where_clause).len() == 0;
            for &projection in &subject.projections {
                self.text.push_str(if first { " where " } else { "," });
                self.copy(file, projection)?;
                self.text.push(':');
                extra_bounds(self, projection)?;
                first = false;
            }
        }
        self.text.push_str(" {");
        Ok(())
    }
}

fn clone_arm(
    file: &load::File,
    case: &Case,
    fields: &[Field],
    path: &str,
    method: &str,
    implementation: &mut Implementation,
) -> RenderResult {
    let Some((open, close)) = standard::delimiters(case.shape) else {
        write!(implementation.text, "&{path} => {path},")?;
        return Ok(());
    };
    for pattern in [true, false] {
        if pattern {
            implementation.text.push('&');
        }
        write!(implementation.text, "{path}{open}")?;
        for (index, field) in fields.iter().enumerate() {
            if let Some(name) = field.name {
                write!(implementation.text, "{}:", file.source.spelling(name))?;
            }
            if pattern {
                write!(implementation.text, "ref __derive_field_{index},")?;
            } else {
                implementation.role(Role::Clone);
                write!(implementation.text, "::{method}(__derive_field_{index}),")?;
            }
        }
        implementation.text.push(close);
        implementation
            .text
            .push_str(if pattern { " => " } else { "," });
    }
    Ok(())
}
