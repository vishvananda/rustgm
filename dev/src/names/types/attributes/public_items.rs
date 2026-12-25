mod dead_code;
mod private_bounds;

use crate::fasthash::HashSet;

use crate::names::source_bindings::Role;
use crate::names::{Access, Kind, Namespace, ROOT, ScopeFlags, Syntax};
use crate::syntax::configuration::NameAttribute;

use super::{
    Attributes, Checker, DefId, FileId, Graph, HashMap, Level, Levels, LintKind, Missing, Result,
    Shape, Site, TypeId, TypedCrate,
};
use crate::names::types::declarations::generics::Argument;
use crate::names::types::declarations::receivers::OwnerKind;
use crate::names::types::regions::Predicate;
use crate::names::types::store::{List, ObjectBound};

impl Checker<'_> {
    pub(in crate::names::types) fn check_public_type_stability(&self) -> Result<()> {
        if !self.graph.requests_feature("staged_api") {
            return Ok(());
        }
        let hidden = HashSet::default();
        let mut reach: Option<Reach<'_>> = None;
        let mut is_public = |index: usize| -> Result<bool> {
            if let Some(work) = &reach {
                return Ok(work.public[index]);
            }
            Ok(reach
                .insert(Reach::collect(self.graph, &self.typed, &hidden)?)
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
        let type_names = levels
            .clone()
            .any(|levels| levels[LintKind::NonCamelCaseTypes as usize] != Level::Allow);
        let private_bounds = levels
            .clone()
            .any(|levels| levels[LintKind::PrivateBounds as usize] != Level::Allow);
        let public_lints = levels.any(active);
        if type_names {
            self.type_names(graph, typed)?;
        }
        if private_bounds {
            self.private_bounds(graph, typed)?;
        }
        if !public_lints {
            return Ok(());
        }
        let (documented, doc_hidden) = collect_doc_sites(graph);
        let reach = Reach::collect(graph, typed, &doc_hidden)?;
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
                if reach.doc_visible[index] && !documented.contains(&site) && reach.named[index] {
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
            } else if !graph
                .expansion
                .as_ref()
                .is_some_and(|expansion| expansion.item_from_external_macro(graph, site))
            {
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

    pub(in crate::names::types) fn dead_code(
        &mut self,
        graph: &Graph,
        typed: &TypedCrate,
        library: Option<&super::super::linkage::Library>,
    ) -> Result<()> {
        if graph.source_options.cap_lints {
            return Ok(());
        }
        let active = self
            .file_levels
            .iter()
            .chain(
                self.levels
                    .iter()
                    .flatten()
                    .filter_map(|(_, levels)| levels.as_ref()),
            )
            .any(|levels| levels[LintKind::DeadCode as usize] != Level::Allow);
        if !active {
            return Ok(());
        }
        let hidden = HashSet::default();
        let reach = Reach::collect(graph, typed, &hidden)?;
        self.dead_values(graph, typed, library, &reach.public)
    }
}

fn collect_doc_sites(graph: &Graph) -> (HashSet<Site>, HashSet<Site>) {
    let mut documented = HashSet::default();
    let mut doc_hidden = HashSet::default();
    let mut file_documented = vec![false; graph.modules.files.len()];
    let mut file_hidden = vec![false; graph.modules.files.len()];
    for (index, file) in graph.modules.files.iter().enumerate() {
        for &(owner, attr) in &file.configuration.name_attributes {
            if !file.configuration.is_active(owner) {
                continue;
            }
            let Some(node) = file.unwrap(owner) else {
                continue;
            };
            let site = Site {
                file: FileId::new(index),
                node,
            };
            let is_crate_root = matches!(file.arena.node(node).kind, Syntax::Crate(..));
            match attr {
                NameAttribute::Documented => {
                    documented.insert(site);
                    if is_crate_root {
                        file_documented[index] = true;
                    }
                }
                NameAttribute::DocHidden => {
                    doc_hidden.insert(site);
                    if is_crate_root {
                        file_hidden[index] = true;
                    }
                }
                _ => {}
            }
        }
    }
    for module in &graph.modules.records {
        let Some(decl) = module.declaration else {
            continue;
        };
        if decl.file != module.file {
            if file_documented[module.file.index()] {
                documented.insert(decl);
            }
            if file_hidden[module.file.index()] {
                doc_hidden.insert(decl);
            }
        }
    }
    (documented, doc_hidden)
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
    doc_hidden: &'a HashSet<Site>,
    public: Vec<bool>,
    named: Vec<bool>,
    doc_visible: Vec<bool>,
    defs: Vec<DefId>,
    seen_types: Vec<bool>,
    types: Vec<TypeId>,
    result_edges: HashMap<DefId, Vec<ResultEdge>>,
    inherent_items: HashMap<DefId, Vec<(DefId, Option<Site>)>>,
    reached_impls: HashSet<DefId>,
}

#[derive(Clone, Copy)]
struct ResultEdge {
    trait_def: DefId,
    receiver: Option<DefId>,
    owner: DefId,
    subject: TypeId,
    arguments: List,
}

impl<'a> Reach<'a> {
    fn collect(
        graph: &'a Graph,
        typed: &'a TypedCrate,
        doc_hidden: &'a HashSet<Site>,
    ) -> Result<Self> {
        let mut inherent_items: HashMap<DefId, Vec<(DefId, Option<Site>)>> = HashMap::default();
        let mut always_public_inherent = Vec::new();
        for member in &typed.associated.members {
            if member.def.index() >= graph.definitions.len()
                || graph.def(member.def).access != Access::PUBLIC
            {
                continue;
            }
            let owner = typed.associated.owners[member.owner as usize];
            if !matches!(owner.kind, OwnerKind::Inherent) {
                continue;
            }
            let impl_site = graph.def(owner.self_def).site;
            let head = typed
                .definitions
                .get(owner.self_def.index())
                .copied()
                .flatten()
                .and_then(|ty| inherent_head(typed, ty));
            if let Some(def) = head.filter(|def| def.index() < graph.definitions.len()) {
                inherent_items
                    .entry(def)
                    .or_default()
                    .push((member.def, impl_site));
            } else {
                always_public_inherent.push((member.def, impl_site));
            }
        }
        let (result_edges, initial_impls) = Self::result_edges(graph, typed);
        let mut work = Self {
            graph,
            typed,
            doc_hidden,
            public: vec![false; graph.definitions.len()],
            named: vec![false; graph.definitions.len()],
            doc_visible: vec![false; graph.definitions.len()],
            defs: Vec::new(),
            seen_types: vec![false; typed.types.shapes.len()],
            types: Vec::new(),
            result_edges,
            inherent_items,
            reached_impls: HashSet::default(),
        };
        work.declaration(
            graph
                .modules
                .get(ROOT)
                .definition
                .ok_or(Missing("root module"))?,
            true,
            true,
        );
        for (member_def, impl_site) in always_public_inherent {
            let visible = !impl_site.is_some_and(|site| doc_hidden.contains(&site));
            work.declaration(member_def, true, visible);
        }
        for edge in initial_impls {
            work.activate_impl(edge);
        }
        while let Some(def) = work.defs.pop() {
            work.visit_declaration(def);
            while let Some(ty) = work.types.pop() {
                if !std::mem::replace(&mut work.seen_types[ty.index()], true) {
                    work.visit_type(ty);
                }
            }
        }
        Ok(work)
    }

    fn is_hidden(&self, def: DefId) -> bool {
        self.graph
            .def(def)
            .site
            .is_some_and(|site| self.doc_hidden.contains(&site))
    }

    fn is_reachable_def(&self, def: DefId) -> bool {
        self.public[def.index()] || self.graph.def(def).site.is_none()
    }

    fn activate_impl(&mut self, edge: ResultEdge) {
        if !self.reached_impls.insert(edge.owner) {
            return;
        }
        self.types.push(edge.subject);
        self.type_arguments(edge.arguments);
        if let Some(results) = &self.typed.traits.results {
            for &(_, result) in results.members(edge.owner) {
                self.declaration(result, false, false);
            }
        }
    }

    fn result_edges(
        graph: &Graph,
        typed: &TypedCrate,
    ) -> (HashMap<DefId, Vec<ResultEdge>>, Vec<ResultEdge>) {
        let mut edges = HashMap::<_, Vec<_>>::default();
        let mut initial = Vec::new();
        for checked in &typed.traits.implementations {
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
                subject: checked.application.subject,
                arguments: checked.application.arguments,
            };
            let trait_external = graph.def(edge.trait_def).site.is_none();
            let receiver_external = receiver.is_none_or(|r| graph.def(r).site.is_none());
            if trait_external && receiver_external {
                initial.push(edge);
                continue;
            }
            if !trait_external {
                edges.entry(edge.trait_def).or_default().push(edge);
            }
            if let Some(receiver) =
                receiver.filter(|&receiver| !receiver_external && receiver != edge.trait_def)
            {
                edges.entry(receiver).or_default().push(edge);
            }
        }
        (edges, initial)
    }

    fn declaration(&mut self, def: DefId, named: bool, doc_visible: bool) {
        let doc_vis = doc_visible && !self.is_hidden(def);
        let newly_public = !std::mem::replace(&mut self.public[def.index()], true);
        let newly_named = named && !std::mem::replace(&mut self.named[def.index()], true);
        let newly_doc_vis = doc_vis && !std::mem::replace(&mut self.doc_visible[def.index()], true);
        if newly_public || newly_named || newly_doc_vis {
            self.defs.push(def);
        }
    }

    fn visit_declaration(&mut self, def: DefId) {
        if let Some(edges) = self.result_edges.remove(&def) {
            for edge in edges {
                if self.is_reachable_def(edge.trait_def)
                    && edge.receiver.is_none_or(|r| self.is_reachable_def(r))
                {
                    self.activate_impl(edge);
                }
            }
        }
        let parent_doc_visible = self.doc_visible[def.index()];
        let parent_named = self.named[def.index()];
        if let Some(members) = self.inherent_items.get(&def).cloned() {
            for (member_def, impl_site) in members {
                let visible =
                    parent_doc_visible && !impl_site.is_some_and(|s| self.doc_hidden.contains(&s));
                self.declaration(member_def, parent_named, visible);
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
                    self.declaration(binding.def, true, parent_doc_visible);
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
                self.declaration(parent.definition, false, false);
                self.type_arguments(parent.arguments);
            }
        }
        let predicates = self
            .typed
            .associated
            .predicates
            .get(&def)
            .map(Vec::as_slice)
            .into_iter()
            .chain(
                self.typed
                    .contracts
                    .signatures
                    .get(&def)
                    .map(|contract| contract.predicates.as_slice()),
            )
            .chain(
                self.typed
                    .contracts
                    .nominals
                    .get(&def)
                    .map(|nominal| nominal.declared.as_slice()),
            )
            .chain(self.typed.traits.elaborated.get(&def).map(Vec::as_slice))
            .flatten();
        for &(_, predicate) in predicates {
            match predicate {
                Predicate::Trait(goal) => {
                    self.declaration(goal.definition, false, false);
                    self.types.push(goal.subject);
                    self.type_arguments(goal.arguments);
                }
                Predicate::ProjectionEq(left, right) => {
                    self.types.push(left);
                    self.types.push(right);
                }
                _ => {}
            }
        }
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
                self.declaration(def, false, false);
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
                self.declaration(member, false, false);
                if let Some(results) = &self.typed.traits.results
                    && let Some(trait_def) = results.trait_at(self.graph.def(member).scope)
                {
                    self.declaration(trait_def, false, false);
                }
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
                        | ObjectBound::Marker(def) => self.declaration(def, false, false),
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

fn inherent_head(typed: &TypedCrate, ty: TypeId) -> Option<DefId> {
    match typed.types.get(ty) {
        Shape::Aggregate(def, ..) => Some(def),
        Shape::Object(_, bounds) => {
            typed
                .types
                .object_bound_list(bounds)
                .iter()
                .find_map(|&entry| match entry {
                    ObjectBound::Principal(def, _) => Some(def),
                    _ => None,
                })
        }
        _ => None,
    }
}
