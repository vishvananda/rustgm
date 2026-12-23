mod dead_code;

use crate::fasthash::HashSet;

use crate::names::source_bindings::Role;
use crate::names::{Access, Kind, Namespace, ROOT, ScopeFlags, Syntax};
use crate::syntax::configuration::NameAttribute;

use super::{
    Attributes, Checker, DefId, FileId, Graph, HashMap, Level, Levels, LintKind, Missing, Result,
    Shape, Site, TypeId, TypedCrate,
};
use crate::names::types::declarations::generics::Argument;
use crate::names::types::store::{List, ObjectBound};

impl Checker<'_> {
    pub(in crate::names::types) fn check_public_type_stability(&self) -> Result<()> {
        if !self.graph.requests_feature("staged_api") {
            return Ok(());
        }
        let mut reach: Option<Reach<'_>> = None;
        let mut is_public = |index: usize| -> Result<bool> {
            if let Some(work) = &reach {
                return Ok(work.public[index]);
            }
            Ok(reach
                .insert(Reach::collect(self.graph, &self.typed)?)
                .public[index])
        };
        for (index, definition) in self.graph.definitions.locals() {
            let def = DefId::new(index);
            if self.graph.needs_type_stability(def) && is_public(index)? {
                return Err(self.error(
                    definition.source_site()?,
                    "public declaration has missing library stability attribute",
                ));
            }
            if definition.kind == Kind::Function
                && let Some(&owner) = self.inherent.methods.get(&def)
                && self.graph.needs_impl_const_stability(def, owner)
                && let Shape::Aggregate(def, ..) =
                    self.typed.types.get(self.typed.definition_type(owner)?)
                && is_public(def.index())?
            {
                return Err(self.error(
                    definition.source_site()?,
                    "public const declaration has missing const library stability attribute",
                ));
            }
        }
        Ok(())
    }
}

fn camel_case(name: &str) -> bool {
    let text = name.trim_matches('_');
    // Georgian Mkhedruli keeps the same letters in title case. Other
    // uncased identifiers, including numeric components, can also flank
    // an underscore without breaking the naming convention.
    let cased = |c: char| {
        if c.is_ascii() {
            c.is_ascii_alphabetic()
        } else {
            !matches!(c, '\u{10D0}'..='\u{10FF}') && c.to_lowercase().ne(c.to_uppercase())
        }
    };
    if text.starts_with(|c: char| c.is_lowercase() && cased(c)) || text.contains("__") {
        return false;
    }
    let mut chars = text.chars().peekable();
    let mut previous = None;
    while let Some(c) = chars.next() {
        if c == '_' && (previous.is_some_and(cased) || chars.peek().copied().is_some_and(cased)) {
            return false;
        }
        previous = Some(c);
    }
    true
}

impl Attributes {
    fn type_names(&mut self, graph: &Graph, typed: &TypedCrate) -> Result<()> {
        let lint = LintKind::NonCamelCaseTypes;
        for (index, definition) in graph.definitions.locals() {
            let Some(site) = definition.site else {
                continue;
            };
            // Unit and tuple variants have both a type and a value entry.
            // Only the type entry declares the spelling.
            if definition.namespace != Namespace::Type {
                continue;
            }
            let label = match definition.kind {
                Kind::Alias => {
                    let flags = graph.scope(definition.scope).flags;
                    if flags.has(ScopeFlags::ASSOCIATED) {
                        if !flags.has(ScopeFlags::TRAIT_BODY) {
                            // A trait implementation must repeat the trait's name.
                            continue;
                        }
                        "associated type"
                    } else {
                        "type"
                    }
                }
                Kind::Generic => "type parameter",
                Kind::Struct | Kind::Enum => {
                    if let Some(Shape::Aggregate(_, nominal, ..)) =
                        typed.definitions[index].map(|ty| typed.types.get(ty))
                        && typed.aggregates.nominals[nominal as usize].repr.c
                    {
                        continue;
                    }
                    "type"
                }
                Kind::Variant | Kind::Trait | Kind::TraitAlias | Kind::ForeignType => {
                    definition.kind.label()
                }
                _ => continue,
            };
            let name = graph.names.get(definition.name);
            if camel_case(name) {
                continue;
            }
            let file = graph.modules.file(site.file);
            let items = &file.arena.items;
            let span = match graph.syntax(site) {
                Syntax::Variant(id) => items.variants[id as usize].name,
                Syntax::Generic(id) => items.generics[id as usize].name,
                Syntax::Item(id, _) => items.records[id.0 as usize]
                    .name
                    .ok_or(Missing("type name"))?,
                _ => continue,
            };
            let at = span.start;
            // A built-in derive copies the original generic parameters.
            // Only their source declaration introduces those names.
            if definition.kind == Kind::Generic
                && graph
                    .expansion
                    .as_ref()
                    .is_some_and(|expansion| expansion.generated_by_derive(site.file, at))
            {
                continue;
            }
            // The declaration owns the policy. Its identifier may come
            // from a macro argument and retain the caller's token origin.
            let levels = self.levels_at(graph, site.file, file.span(site.node).start);
            if levels[lint as usize] != Level::Allow {
                self.lint(
                    graph,
                    site.file,
                    at,
                    lint,
                    levels,
                    format!("{label} `{name}` should have an upper camel case name"),
                )?;
            }
        }
        Ok(())
    }

    pub(in crate::names::types) fn public_items(
        &mut self,
        graph: &Graph,
        typed: &TypedCrate,
        library: Option<&super::super::linkage::Library>,
    ) -> Result<()> {
        let lints = [
            LintKind::UnreachablePub,
            LintKind::MissingDocs,
            LintKind::MissingDebugImplementations,
        ];
        let active = |levels: &Levels| {
            lints
                .iter()
                .any(|&kind| levels[kind as usize] != Level::Allow)
        };
        if graph.source_options.cap_lints {
            return Ok(());
        }
        let mut levels = self.file_levels.iter().chain(
            self.levels
                .iter()
                .flatten()
                .filter_map(|(_, levels)| levels.as_ref()),
        );
        let dead_code = levels
            .clone()
            .any(|levels| levels[LintKind::DeadCode as usize] != Level::Allow);
        let type_names = levels
            .clone()
            .any(|levels| levels[LintKind::NonCamelCaseTypes as usize] != Level::Allow);
        let public_lints = levels.any(active);
        if type_names {
            self.type_names(graph, typed)?;
        }
        if !dead_code && !public_lints {
            return Ok(());
        }
        let reach = Reach::collect(graph, typed)?;
        if dead_code {
            self.dead_values(graph, typed, library, &reach.public)?;
        }
        if !public_lints {
            return Ok(());
        }
        let documented: HashSet<_> = graph
            .modules
            .files
            .iter()
            .enumerate()
            .flat_map(|(index, file)| {
                file.configuration
                    .name_attributes
                    .iter()
                    .filter_map(move |&(owner, attr)| {
                        (matches!(attr, NameAttribute::Documented)
                            && file.configuration.is_active(owner))
                        .then(|| file.unwrap(owner))
                        .flatten()
                        .map(|node| Site {
                            file: FileId::new(index),
                            node,
                        })
                    })
            })
            .collect();
        let mut emitted = HashSet::default();
        let debug_lint = LintKind::MissingDebugImplementations;
        let mut debug_implementations = None;
        for (index, definition) in graph.definitions.locals() {
            if !matches!(
                definition.kind,
                Kind::Module
                    | Kind::Struct
                    | Kind::Enum
                    | Kind::Trait
                    | Kind::TraitAlias
                    | Kind::Alias
                    | Kind::Function
                    | Kind::Const
                    | Kind::Static
                    | Kind::Macro
            ) || definition.access != Access::PUBLIC
            {
                continue;
            }
            let Some(site) = definition.site else {
                continue;
            };
            let at = graph.modules.file(site.file).span(site.node).start;
            let levels = self.levels_at(graph, site.file, at);
            if !active(&levels) || !emitted.insert(site) {
                continue;
            }
            if reach.public[index] {
                if !documented.contains(&site) && reach.named[index] {
                    self.lint(
                        graph,
                        site.file,
                        at,
                        LintKind::MissingDocs,
                        levels,
                        "exported declaration is missing documentation",
                    )?;
                }
                if levels[debug_lint as usize] != Level::Allow
                    && matches!(definition.kind, Kind::Struct | Kind::Enum)
                    && !debug_implementations
                        .get_or_insert_with(|| debug_implementations_for(graph, typed))
                        .contains(&DefId::new(index))
                {
                    self.lint(
                        graph,
                        site.file,
                        at,
                        debug_lint,
                        levels,
                        "reachable type does not implement Debug",
                    )?;
                }
            } else {
                self.lint(
                    graph,
                    site.file,
                    at,
                    LintKind::UnreachablePub,
                    levels,
                    "public item is unreachable from the crate root",
                )?;
            }
        }
        Ok(())
    }
}

impl Checker<'_> {
    pub(in crate::names::types) fn lint_multiple_supertrait_upcastable(&mut self) -> Result<()> {
        let lint = LintKind::MultipleSupertraitUpcastable;
        let Some(attributes) = &self.attributes else {
            return Ok(());
        };
        let active = |levels: &Levels| levels[lint as usize] != Level::Allow;
        if self.graph.source_options.cap_lints || !attributes.upcast_lint {
            return Ok(());
        }
        let graph = self.graph;
        let mut compatible = HashMap::default();
        for (index, definition) in graph.definitions.locals() {
            let Some(site) = definition.site.filter(|_| definition.kind == Kind::Trait) else {
                continue;
            };
            let at = graph.modules.file(site.file).span(site.node).start;
            let levels = self
                .attributes
                .as_ref()
                .ok_or(Missing("checked attributes"))?
                .levels_at(graph, site.file, at);
            if active(&levels)
                && self.multiple_upcast_supertraits(DefId::new(index), &mut compatible)?
            {
                self.attributes
                    .as_mut()
                    .ok_or(Missing("checked attributes"))?
                    .lint(
                        graph,
                        site.file,
                        at,
                        lint,
                        levels,
                        "dyn-compatible trait has multiple direct supertraits",
                    )?;
            }
        }
        Ok(())
    }
}

fn debug_implementations_for(graph: &Graph, typed: &TypedCrate) -> HashSet<DefId> {
    let Some(debug) = graph.role(Role::Debug) else {
        return HashSet::default();
    };
    typed
        .traits
        .implementations
        .iter()
        .filter_map(|implementation| {
            let application = implementation.application;
            if application.definition == debug
                && !graph.policy_flag(implementation.owner, crate::names::api_policy::NEGATIVE)
                && let Shape::Aggregate(def, ..) = typed.types.get(application.subject)
            {
                Some(def)
            } else {
                None
            }
        })
        .collect()
}

struct Reach<'a> {
    graph: &'a Graph,
    typed: &'a TypedCrate,
    public: Vec<bool>,
    named: Vec<bool>,
    defs: Vec<DefId>,
    seen_types: Vec<bool>,
    types: Vec<TypeId>,
    result_edges: HashMap<DefId, Vec<ResultEdge>>,
    reached_impls: HashSet<DefId>,
}

#[derive(Clone, Copy)]
struct ResultEdge {
    trait_def: DefId,
    receiver: Option<DefId>,
    owner: DefId,
}

impl<'a> Reach<'a> {
    fn collect(graph: &'a Graph, typed: &'a TypedCrate) -> Result<Self> {
        let mut work = Self {
            graph,
            typed,
            public: vec![false; graph.definitions.len()],
            named: vec![false; graph.definitions.len()],
            defs: Vec::new(),
            seen_types: vec![false; typed.types.shapes.len()],
            types: Vec::new(),
            result_edges: Self::result_edges(typed),
            reached_impls: HashSet::default(),
        };
        work.declaration(
            graph
                .modules
                .get(ROOT)
                .definition
                .ok_or(Missing("root module"))?,
            true,
        );
        while let Some(def) = work.defs.pop() {
            work.visit_declaration(def)?;
            while let Some(ty) = work.types.pop() {
                if !std::mem::replace(&mut work.seen_types[ty.index()], true) {
                    work.visit_type(ty);
                }
            }
        }
        Ok(work)
    }

    fn result_edges(typed: &TypedCrate) -> HashMap<DefId, Vec<ResultEdge>> {
        let mut edges = HashMap::<_, Vec<_>>::default();
        let Some(results) = &typed.traits.results else {
            return edges;
        };
        for checked in &typed.traits.implementations {
            if results.members(checked.owner).is_empty() {
                continue;
            }
            let mut ty = checked.application.subject;
            let receiver = loop {
                match typed.types.get(ty) {
                    Shape::Aggregate(def, ..) => break Some(def),
                    Shape::Reference(_, _, child) | Shape::Pointer(_, child) => ty = child,
                    _ => break None,
                }
            };
            let edge = ResultEdge {
                trait_def: checked.application.definition,
                receiver,
                owner: checked.owner,
            };
            edges.entry(edge.trait_def).or_default().push(edge);
            if let Some(receiver) = receiver.filter(|&receiver| receiver != edge.trait_def) {
                edges.entry(receiver).or_default().push(edge);
            }
        }
        edges
    }

    fn declaration(&mut self, def: DefId, named: bool) {
        self.named[def.index()] |= named;
        if !std::mem::replace(&mut self.public[def.index()], true) {
            self.defs.push(def);
        }
    }

    fn visit_declaration(&mut self, def: DefId) -> Result<()> {
        if let Some(edges) = self.result_edges.remove(&def) {
            let results = self
                .typed
                .traits
                .results
                .as_ref()
                .ok_or(Missing("trait results"))?;
            for edge in edges {
                if self.public[edge.trait_def.index()]
                    && edge
                        .receiver
                        .is_none_or(|receiver| self.public[receiver.index()])
                    && self.reached_impls.insert(edge.owner)
                {
                    for &(_, result) in results.members(edge.owner) {
                        self.declaration(result, false);
                    }
                }
            }
        }
        if let Some(scope) = self.graph.def(def).members {
            let mut slot = self.graph.scope(scope).first;
            while let Some(id) = slot {
                let entry = &self.graph.slots[id.index()];
                slot = entry.next;
                if let Some(binding) = entry
                    .binding
                    .filter(|binding| !binding.ambiguous && binding.access == Access::PUBLIC)
                {
                    self.declaration(binding.def, true);
                }
            }
        }
        let ty = self.typed.definitions[def.index()];
        self.types.extend(ty);
        if let Some(Shape::Aggregate(nominal_def, nominal, ..)) =
            ty.map(|ty| self.typed.types.get(ty))
            && nominal_def == def
            && matches!(self.graph.def(def).kind, Kind::Struct | Kind::Enum)
        {
            let aggregates = &self.typed.aggregates;
            let variants = &aggregates.nominals[nominal as usize].variants;
            for variant in &aggregates.variants[variants.start as usize..variants.end as usize] {
                let fields =
                    &aggregates.fields[variant.fields.start as usize..variant.fields.end as usize];
                self.types.extend(
                    fields
                        .iter()
                        .filter(|field| field.access == Access::PUBLIC)
                        .map(|field| field.ty),
                );
            }
        }
        if let Some(parents) = self.typed.traits.supertraits.get(&def) {
            for (_, parent) in parents {
                self.declaration(parent.definition, false);
                self.type_arguments(parent.arguments);
            }
        }
        Ok(())
    }

    fn type_arguments(&mut self, arguments: List) {
        self.types.extend(
            self.typed
                .types
                .arguments
                .get(arguments)
                .iter()
                .filter_map(|arg| match arg {
                    Argument::Type(ty) => ty.concrete(),
                    Argument::Const(_) => None,
                }),
        );
    }

    fn visit_type(&mut self, ty: TypeId) {
        match self.typed.types.get(ty) {
            Shape::Aggregate(def, _, _, args) => {
                self.declaration(def, false);
                self.type_arguments(args);
            }
            Shape::Item(_, sig, args, _) => {
                self.types.push(sig);
                self.type_arguments(args);
            }
            Shape::Function {
                parameters, result, ..
            } => {
                self.types.extend(self.typed.types.lists.get(parameters));
                self.types.push(result);
            }
            Shape::Tuple(children) => self.types.extend(self.typed.types.lists.get(children)),
            Shape::Array(child, _)
            | Shape::DependentArray(child, _)
            | Shape::Slice(child)
            | Shape::Pointer(_, child)
            | Shape::Reference(_, _, child) => self.types.push(child),
            Shape::Projection(member, subject, _, args) => {
                self.declaration(member, false);
                self.types.push(subject);
                self.type_arguments(args);
            }
            Shape::Object(_, bounds) => {
                for &entry in self.typed.types.object_bound_list(bounds) {
                    match entry {
                        ObjectBound::Principal(def, _)
                        | ObjectBound::Supertrait(def, _)
                        | ObjectBound::Equality(def, _, _)
                        | ObjectBound::InheritedMarker(def)
                        | ObjectBound::Marker(def) => self.declaration(def, false),
                        ObjectBound::SelfOutlives(_) => {}
                    }
                    self.types.extend(entry.result());
                    if let Some(inputs) = entry.inputs() {
                        self.type_arguments(inputs.arguments);
                    }
                }
            }
            Shape::Opaque(_, _, _, args) => self.type_arguments(args),
            _ => {}
        }
    }
}
