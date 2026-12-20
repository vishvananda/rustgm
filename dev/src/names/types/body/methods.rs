mod receiver_conversion;
use super::super::declarations::generics::{Argument, split_arguments};
use super::super::declarations::receivers::{ReceiverLayer, receiver_type_step};
use super::super::declarations::traits::{
    Application, Goal, Implementation, InherentMatch, Outcome,
};
use super::super::regions::substitute::Substitution;
use super::super::store::List;
use super::{
    Body, CapabilityCause, Children, Class, DefId, DerefStep, FileId, FloatType, IntType, Kind,
    MethodCall, Missing, Namespace, NodeId, NodeLink, NonZeroU32, Predicate, Primitive, Reference,
    Region, RegionCoercion, RegionFact, RegionOrigin, Relation, Result, Shape, Site, Span, Syntax,
    Term, TypeId, Value, call, declarations, regions, store,
};
use crate::names::types::FactResult;

mod callable;
mod deferred_calls;
mod deref;
mod inherent_capture;
mod quantified;
mod receiver;

enum MethodSelection {
    Inherent {
        method: DefId,
        subject: Term,
        lookups: ReceiverLookups,
    },
    Trait(LexicalSelection),
    Bound(super::traits::BoundChoice),
    BuiltinInherent(Term, DefId),
}

pub(super) enum ReceiverMatch<'a> {
    No,
    Exact,
    Legacy(TypeId, &'a [ReceiverLayer]),
}

#[derive(Default)]
struct ReceiverLookups {
    first: Option<Term>,
    rest: Vec<Term>,
}

/// What a receiver probe passed over. Overloaded dereference continues the
/// probe, so a miss is reported only after its last step.
#[derive(Default)]
struct ProbeMisses {
    /// Some step had inherent candidates and none of them applied.
    inherent_mismatch: bool,
    /// The first applicable inherent method whose library feature is
    /// unavailable. Its use is an error only when nothing else applies.
    unavailable: Option<DefId>,
}

impl ReceiverLookups {
    fn push(&mut self, base: Term) {
        if self.first.is_none() {
            self.first = Some(base);
        } else {
            self.rest.push(base);
        }
    }

    fn retain(self, body: &mut Body<'_, '_>) {
        for base in self.first.into_iter().chain(self.rest) {
            body.retain_receiver_shape(base, false);
            body.retain_receiver_shape(base, true);
        }
    }
}

pub(super) enum LexicalSelection {
    Exact(TraitSelection),
    Inferred {
        declaration: DefId,
        definition: DefId,
        subject: Term,
        autoref: Option<bool>,
    },
}

impl LexicalSelection {
    fn origin(&self) -> (DefId, DefId, Option<bool>) {
        match *self {
            Self::Exact(ref selection) => (selection.declaration, selection.goal.definition, None),
            Self::Inferred {
                declaration,
                definition,
                autoref,
                ..
            } => (declaration, definition, autoref),
        }
    }
}

pub(super) struct TraitSelection {
    pub(super) declaration: DefId,
    pub(super) goal: Application,
    implementation: Implementation,
    arguments: Vec<Argument>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ReceiverInspection {
    Immediate,
    AssociatedOutput,
    QuantifiedBound,
    QuantifiedTypeArguments(u32),
    QuantifiedFamily(NonZeroU32),
    InherentBorrow,
    InherentConstructor,
    InherentConditions,
    OpaqueCapture,
    OpaqueProducer,
    OpaqueLookup,
    OpaqueBodyCall,
    OpaqueDefault(TypeId),
    OpaqueSelf,
    ExclusiveResult,
    BorrowedFamily,
    CapturedFamily(List),
}

impl ReceiverInspection {
    pub(super) fn retains_inherent_lookup(self) -> bool {
        matches!(
            self,
            Self::InherentBorrow
                | Self::InherentConstructor
                | Self::InherentConditions
                | Self::OpaqueCapture
        )
    }

    pub(super) fn quantified(self) -> bool {
        matches!(
            self,
            Self::QuantifiedBound | Self::QuantifiedTypeArguments(_) | Self::QuantifiedFamily(_)
        )
    }

    pub(super) fn borrowed_family(self) -> bool {
        matches!(self, Self::BorrowedFamily | Self::CapturedFamily(_))
    }

    pub(super) fn delays_item(self) -> bool {
        !matches!(
            self,
            Self::Immediate | Self::AssociatedOutput | Self::QuantifiedBound
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReceiverLifetimes {
    Ordinary,
    Bound(List),
    ReferenceSelf,
    OpenedReferenceSelf(NonZeroU32),
    OpenedQuantified(NonZeroU32),
    OpenedAssociated(NonZeroU32),
    CheckedFamily(Term),
}

#[derive(Clone, Copy)]
pub(super) enum OpenedReceiver {
    Single(Region),
    Binders(NonZeroU32),
}

/// Whether a receiver probe assembles the inherent methods of its receiver.
#[derive(Clone, Copy, PartialEq, Eq)]
enum InherentCandidates {
    Include,
    /// A primitive head probed for a numeric inference variable. The
    /// variable has no inherent methods, so only bound and in-scope trait
    /// methods apply; `{integer}.pow(2)` finds no method.
    Exclude,
}

#[derive(Clone, Copy)]
pub(super) struct SelectedReceiver {
    pub(super) base: Term,
    pub(super) dereferences: u8,
    pub(super) borrow: Option<bool>,
    unsize: bool,
    pub(super) borrow_term: Option<Term>,
    pub(super) argument_borrows: Option<NonZeroU32>,
    lifetimes: ReceiverLifetimes,
    pub(super) inspection: ReceiverInspection,
}

impl SelectedReceiver {
    pub(super) fn family_invocation(self) -> Option<Term> {
        match self.lifetimes {
            ReceiverLifetimes::CheckedFamily(signature) => Some(signature),
            _ => None,
        }
    }

    pub(super) fn opened_regions(self) -> Option<OpenedReceiver> {
        match self.lifetimes {
            ReceiverLifetimes::OpenedReferenceSelf(region)
            | ReceiverLifetimes::OpenedQuantified(region) => {
                Some(OpenedReceiver::Single(Region::Pending(region)))
            }
            ReceiverLifetimes::OpenedAssociated(slots) => Some(OpenedReceiver::Binders(slots)),
            _ => None,
        }
    }

    pub(super) fn borrows_reference_self(self) -> bool {
        self.lifetimes == ReceiverLifetimes::ReferenceSelf
    }

    pub(super) fn open_reference_self(&mut self, region: Region) {
        let Region::Pending(id) = region else {
            unreachable!();
        };
        self.lifetimes = ReceiverLifetimes::OpenedReferenceSelf(id);
    }
}

pub(super) struct PendingMethodCall {
    source: Site,
    callable: Term,
    receiver: Term,
    pub(super) actual: Term,
    borrowed: bool,
    coercion: Option<RegionCoercion>,
    dereferences: u8,
    deferred_exclusive_lookup: bool,
}

impl PendingMethodCall {
    pub(super) fn value_receiver(&self) -> Option<(Site, Term)> {
        (!self.borrowed).then_some((self.source, self.actual))
    }

    pub(super) fn region_coercion(&self) -> Option<(Site, Term, Term, RegionCoercion)> {
        self.coercion
            .map(|kind| (self.source, self.actual, self.receiver, kind))
    }

    pub(super) fn receiver_borrow(&self) -> Option<(Site, Term, u32)> {
        self.borrowed
            .then_some((self.source, self.actual, u32::from(self.dereferences)))
    }
}

pub(super) struct ReceiverContext {
    pub(super) source: Site,
    pub(super) constructor: Option<Term>,
    pub(super) method: Option<crate::names::NameId>,
    pub(super) argument_borrows: Option<NonZeroU32>,
    pub(super) call: NodeId,
    pub(super) owned_constructor: bool,
}

#[derive(Clone, Copy)]
pub(super) struct OpaqueLookup {
    method: u32,
    signature: Term,
    argument_borrows: Option<NonZeroU32>,
}

impl Body<'_, '_> {
    pub(super) fn self_constructor(&mut self, site: Site, owner: DefId) -> Result<Value> {
        self.checker.check_self_arguments(site)?;
        let typed = &self.checker.typed;
        let target = typed.definitions[owner.index()].ok_or_else(|| {
            self.checker
                .error(site, "Self value requires an implementation")
        })?;
        let Shape::Aggregate(def, nominal, ..) = typed.types.get(target) else {
            let message = if matches!(typed.types.get(target), Shape::Parameter(..)) {
                "trait Self has no concrete constructor"
            } else {
                "Self value requires a tuple or unit struct"
            };
            return Err(self.checker.error(site, message));
        };
        let graph = self.checker.graph;
        if graph.def(def).kind == Kind::Enum {
            return Err(self
                .checker
                .error(site, "Self value requires a tuple or unit struct"));
        }
        let constructor = typed.aggregates.nominals[nominal as usize]
            .constructor
            .ok_or_else(|| {
                self.checker
                    .error(site, "Self value requires a tuple or unit constructor")
            })?;
        if !graph.allows(graph.def(constructor).access, self.module) {
            return Err(self.checker.error(site, "Self constructor is private"));
        }
        if self.const_query {
            self.checker
                .require_const_constructor(constructor, site, Some(target))?;
        }
        let term = self.selected_constructor(site, constructor, target.into())?;
        self.checker.references.insert(site, constructor);
        self.record_path_binding(site, constructor);
        Ok(Value::new(term))
    }

    pub(super) fn method_arguments(&self, site: Site) -> Result<Option<(Vec<Site>, Vec<Site>)>> {
        self.method_segment(site)
            .map(|leaf| split_arguments(self.checker, leaf))
            .transpose()
    }

    fn method_segment(&self, site: Site) -> Option<Site> {
        match self.checker.syntax(site) {
            Syntax::Qualified(_, _, path) => Some(site.child(path)),
            Syntax::GenericMethodCall(_, method, _) => Some(site.child(method)),
            Syntax::Path(_, segments) => self.checker.children(site, segments).next_back(),
            _ => None,
        }
    }

    pub(super) fn method_value_arguments(
        &mut self,
        site: Site,
        method: DefId,
    ) -> Result<Vec<Argument>> {
        use crate::syntax::items::GenericKind;

        let (_, explicit) = self.method_arguments(site)?.unwrap_or_default();
        let params = &self.checker.generics.parameters[self.checker.generics.range(method)];
        if explicit.len() > params.len() {
            let source = match self.checker.syntax(site) {
                Syntax::Qualified(..) | Syntax::Path(..) => {
                    self.method_segment(site).unwrap_or(site)
                }
                _ => site,
            };
            return Err(self
                .checker
                .error(source, "incorrect number of type and const arguments"));
        }
        for (&argument, param) in explicit.iter().zip(params) {
            let argument = self.transparent(argument);
            let namespace = self
                .checker
                .resolved_type(argument)
                .map(|def| self.checker.graph.def(def).namespace);
            let syntax_kind = match self.checker.syntax(argument) {
                Syntax::Literal(_) | Syntax::Block(..) | Syntax::Unary(..) => {
                    Some(Namespace::Value)
                }
                Syntax::Type(..) | Syntax::NeverType | Syntax::FunctionType(_) => {
                    Some(Namespace::Type)
                }
                _ => None,
            };
            let wrong = matches!(
                (param.kind, syntax_kind.or(namespace)),
                (GenericKind::Const, Some(Namespace::Type))
                    | (GenericKind::Type, Some(Namespace::Value))
            );
            if wrong {
                return Err(self
                    .checker
                    .error(site, "method argument has the wrong generic kind"));
            }
        }
        let first = self.scratch.annotation_roots.len();
        let arguments = self.value_arguments(site, method, &explicit)?;
        for root in &mut self.scratch.annotation_roots[first..] {
            root.capability = CapabilityCause::Argument;
        }
        Ok(arguments)
    }

    /// Whether a path can name an inherent function here. A type-level
    /// constant declares its inherent functions on demand, so none may be
    /// published yet when it names the first one.
    pub(super) fn names_inherent_methods(&self) -> bool {
        self.checker.has_inherent_methods()
            || self.checker.graph.imports_primitive_members()
            || self.const_query && self.checker.early_inherent.is_some()
    }

    pub(super) fn associated_method_path(
        &mut self,
        site: Site,
        owner: DefId,
    ) -> Result<Option<Value>> {
        let inherent = self.names_inherent_methods();
        if !inherent && self.checker.typed.traits.identities.is_empty() {
            return Ok(None);
        }
        let Syntax::Path(_, segments) = self.checker.syntax(site) else {
            return Ok(None);
        };
        let mut segments = self.checker.children(site, segments).rev();
        let Some(method) = segments.next() else {
            return Ok(None);
        };
        let Some(prefix) = segments.next() else {
            return Ok(None);
        };
        self.check_associated_qualifiers(segments)?;
        let explicit = matches!(self.checker.syntax(prefix), Syntax::Applied(..));
        let kind = self.checker.graph.def(owner).kind;
        let default = self.checker.typed.definitions[owner.index()];
        let (actual, captures) = if !inherent {
            (None, None)
        } else if explicit
            && matches!(kind, Kind::Struct | Kind::Enum)
            && let Some(default) = default
            && let Some((actual, captures)) =
                self.open_captured_inherent_path(site, prefix, method, default)?
        {
            (Some(actual), Some(captures))
        } else {
            let actual = match kind {
                Kind::Struct | Kind::Enum if explicit => default
                    .map(|ty| self.nominal_value_at(prefix, ty, site))
                    .transpose()?,
                Kind::Primitive => default.map(Into::into),
                Kind::SelfType => {
                    self.checker.check_self_arguments(prefix)?;
                    // An omitted argument of Self can be an associated
                    // result. Use the caller's equalities before lookup.
                    default
                        .map(|ty| self.normalize_required_type(site, ty).map(Term::from))
                        .transpose()?
                }
                _ => None,
            };
            (actual, None)
        };
        if inherent {
            let nominal = if captures.is_some() {
                Some(owner)
            } else {
                actual
                    .or_else(|| default.map(Into::into))
                    .and_then(|head| self.inherent_receiver_head(head))
            };
            if let Some(nominal) = nominal
                && let Some(value) = self.inherent_qualified(
                    site,
                    prefix,
                    method,
                    nominal,
                    actual,
                    (false, captures),
                )?
            {
                return Ok(Some(value));
            }
        }
        let Some(default) = default.filter(|_| !self.checker.typed.traits.identities.is_empty())
        else {
            return Ok(None);
        };
        // Keep the qualifier opened by inherent lookup. An unopened nominal
        // path needs fresh arguments, including a lifetime-only declaration.
        let subject = match (actual, kind) {
            (Some(actual), _) => actual,
            (None, Kind::Struct | Kind::Enum)
                if explicit
                    || self.checker.parameterized(owner)
                    || self.checker.typed.types.has_regions(default) =>
            {
                if !explicit
                    && !self
                        .method_name(method)
                        .is_some_and(|name| self.checker.trait_visibility.declares(name))
                {
                    return Ok(None);
                }
                self.nominal_value_at(prefix, default, site)?
            }
            (None, Kind::Generic) if explicit => {
                return Err(self
                    .checker
                    .error(prefix, "incorrect number of lifetime arguments"));
            }
            (None, Kind::SelfType) => {
                self.checker.check_self_arguments(prefix)?;
                default.into()
            }
            _ => default.into(),
        };
        self.implicit_trait_value(site, prefix, method, subject)
    }

    pub(super) fn inherent_receiver_head(&mut self, actual: Term) -> Option<DefId> {
        let (_, shape) = self.shape(actual);
        declarations::receivers::inherent_head(
            self.checker.graph,
            &self.checker.typed.types,
            shape?,
        )
    }

    pub(super) fn inherent_qualified(
        &mut self,
        site: Site,
        prefix: Site,
        method: Site,
        nominal: DefId,
        actual: Option<Term>,
        (annotation, path_captures): (bool, Option<Vec<Region>>),
    ) -> Result<Option<Value>> {
        let Some(name) = self.method_name(method) else {
            return Ok(None);
        };
        self.checker.demand_inherent_member(site, nominal, name)?;
        if self.const_query {
            self.checker.require_early_methods(site, (nominal, name))?;
        }
        if !self.checker.inherent.names.contains_key(&(nominal, name)) {
            return Ok(None);
        }
        let mut unavailable = None;
        let (selected, failure) = self.pick_inherent(
            site,
            actual,
            (nominal, name),
            (None, path_captures.is_some()),
            &mut unavailable,
        )?;
        let Some(method) = selected else {
            let lexical_fallback = self.checker.trait_visibility.declares(name);
            if lexical_fallback {
                let subject = if let Some(actual) = actual {
                    actual
                } else {
                    let ty = self.checker.typed.definition_type(nominal)?;
                    self.nominal_value_at(prefix, ty, site)?
                };
                if let Some(item) = self.implicit_trait_value(site, prefix, method, subject)? {
                    return Ok(Some(item));
                }
            }
            if let Some(method) = unavailable {
                // A path resolves like a probe: an applicable trait method
                // in scope replaces an unavailable inherent one.
                self.check_method_availability(site, method)?;
            }
            let candidates = &self.checker.inherent.names[&(nominal, name)];
            let diagnostic = failure.projection_diagnostic().or_else(|| {
                if !lexical_fallback && matches!(failure, InherentMatch::RegionMismatch) {
                    failure.diagnostic()
                } else {
                    None
                }
            });
            let mut message = diagnostic.unwrap_or(if lexical_fallback {
                "no applicable trait method for this prefix"
            } else {
                "no applicable inherent method for this prefix"
            });
            if candidates.count(None) == 1 {
                let candidate = candidates.candidate(None, 0);
                let graph = self.checker.graph;
                if !graph.allows(graph.def(candidate).access, self.module) {
                    message = "inherent method is private";
                } else if let Some(actual) = actual
                    && let Some(ty) = self.known_method_subject(site, actual)?
                    && let Some(closed) =
                        declarations::receivers::closed_shape(&self.checker.typed.types, ty)
                    && self.checker.inherent.names[&(nominal, name)].count(Some(closed)) == 0
                {
                    message = "incompatible types";
                }
            }
            return Err(self.checker.error(site, message));
        };
        let implicit = (self.checker.listing.semantics && actual.is_none() && !annotation)
            .then(|| self.impl_with_unused_lifetimes(method))
            .flatten();
        let actual = if let Some(target) = implicit {
            Some(
                self.region_nominal(prefix, target, site, (prefix, RegionOrigin::Annotation))?
                    .into(),
            )
        } else {
            actual
        };
        let term = if let Some(captures) = path_captures {
            self.check_method_availability(site, method)?;
            self.captured_inherent_item(
                site,
                method,
                actual.ok_or(Missing("actual type"))?,
                &captures,
            )?
        } else {
            self.inherent_item(
                site,
                method,
                actual,
                (implicit.is_some(), ReceiverLookups::default()),
            )?
        };
        self.checker.references.insert(site, method);
        self.record_path_binding(site, method);
        if self.checker.listing.semantics {
            self.checker.typed.associated.paths.push((
                site,
                method,
                self.checker.inherent.methods[&method],
                prefix,
                annotation,
            ));
        }
        Ok(Some(Value::new(term)))
    }

    pub(super) fn qualified_trait(
        &mut self,
        site: Site,
        self_source: Site,
        trait_path: Site,
        method: Site,
    ) -> Result<Value> {
        let definition = self
            .checker
            .resolved_type(trait_path)
            .filter(|def| self.checker.typed.traits.identities.contains_key(def))
            .ok_or_else(|| {
                self.checker
                    .error(trait_path, "qualification requires a user trait")
            })?;
        if let Syntax::Path(_, segments) = self.checker.syntax(method)
            && self.checker.children(method, segments).len() > 1
        {
            let projection = self
                .checker
                .children(method, segments)
                .next()
                .ok_or(Missing("syntax child"))?;
            return Err(self.checker.error(
                projection,
                "qualified trait has no prepared associated type",
            ));
        }
        let name = self.method_name(method).ok_or_else(|| {
            self.checker
                .error(site, "qualified trait has no such method")
        })?;
        let declaration = self
            .checker
            .typed
            .traits
            .method_names
            .get(&(definition, name))
            .copied()
            .ok_or_else(|| {
                self.checker
                    .error(site, "qualified trait has no such method")
            })?;
        let receiver = self.prepare_header_result_receiver(self_source, definition)?;
        let mut subject = self.annotation(self_source)?;
        if let Some((written, applied)) = receiver
            && matches!(subject.concrete(), Some(ty) if ty == written || ty == applied)
        {
            self.checker
                .typed
                .retain_normalized_node(self_source, written, written);
            subject = applied.into();
        }
        let arguments = split_arguments(self.checker, trait_path)?;
        let origin = if self.direct_projected_result(site, declaration)
            || self.direct_callee == Some(site)
                && self.checker.header_receiver_input(declaration).is_some()
            || self.checker.inherited_header_input(declaration).is_some()
        {
            RegionOrigin::ItemArgument
        } else {
            RegionOrigin::Annotation
        };
        let opaque = self.has_trait_opaque_result(declaration);
        let origin = if opaque && self.checker.inspect_generics && self.direct_callee == Some(site)
        {
            RegionOrigin::ItemArgument
        } else {
            origin
        };
        let goal = if opaque && arguments.0.is_empty() {
            let source = if self.checker.inspect_generics && self.direct_callee == Some(site) {
                site
            } else {
                trait_path
            };
            self.inferred_trait_goal(source, definition, subject, &[], &arguments.1)?
        } else {
            self.written_trait_goal(trait_path, subject, definition, arguments, (origin, true))?
        };
        self.prepare_trait_assumptions()?;
        self.retain_header_receiver_qualification(site, self_source, &goal);
        if let Some(selection) = self.exact_trait_choice(site, declaration, &goal)? {
            return self.trait_item(site, selection, Some((self_source, true)), None);
        }
        self.trait_declaration_item(
            site,
            declaration,
            goal,
            Some((Some(self_source), true)),
            (false, None),
            None,
        )
    }

    pub(super) fn exact_trait_choice(
        &mut self,
        site: Site,
        declaration: DefId,
        goal: &Goal,
    ) -> Result<Option<TraitSelection>> {
        if let Some(application) = goal
            .resolve(&mut self.checker.typed.types, &mut self.scratch.terms)
            .map_err(|failure| self.checker.error(site, failure.message()))?
            && self
                .scratch
                .trait_work
                .assumptions
                .matching(goal.definition)
                .is_empty()
            && let Some((implementation, arguments)) = self
                .checker
                .select_trait_implementation(site, application)?
            && self
                .checker
                .owner_predicates(implementation.owner)
                .is_empty()
            && !self
                .checker
                .typed
                .associated
                .header_inputs
                .contains_key(&implementation.owner)
        {
            return Ok(Some(TraitSelection {
                declaration,
                goal: application,
                implementation,
                arguments,
            }));
        }
        Ok(None)
    }

    pub(super) fn trait_item(
        &mut self,
        site: Site,
        selection: TraitSelection,
        path: Option<(Site, bool)>,
        result_hint: Option<Term>,
    ) -> Result<Value> {
        let TraitSelection {
            declaration,
            goal,
            implementation,
            arguments: impl_arguments,
        } = selection;
        let traits = &self.checker.typed.traits;
        let method = traits.dispatched_method(implementation, declaration)?;
        self.check_method_access(site, declaration)?;
        let deferred_specialization = self.checker.for_lowir
            && self
                .checker
                .graph
                .policy_flag(method, crate::names::api_policy::DEFAULT)
            && !self.checker.closed_trait(goal);
        if self.checker.listing.semantics
            || self.has_trait_opaque_result(declaration)
            || method == declaration && goal.lifetimes != List::EMPTY
            || deferred_specialization
        {
            // Keep the trait binder for provided bodies and retain dispatch
            // when an open default can be overridden after substitution.
            let goal = Goal::from_application(&self.checker.typed.types, goal);
            return self.trait_declaration_item(
                site,
                declaration,
                goal,
                path.map(|(source, explicit)| (Some(source), explicit)),
                (false, result_hint),
                None,
            );
        }
        let (candidate, mut arguments) = if method == declaration {
            let mut arguments = vec![goal.subject.into()];
            arguments.extend_from_slice(self.checker.typed.types.arguments.get(goal.arguments));
            (declaration, arguments)
        } else {
            let mut arguments = impl_arguments;
            if self
                .checker
                .typed
                .traits
                .specialization_parent(implementation.owner)
                .is_some()
            {
                use declarations::traits::projections::Selection;
                let captures = self.checker.typed.types.arguments.intern(&arguments);
                let applied = self.checker.defining_method_application(
                    site,
                    goal.definition,
                    declaration,
                    method,
                    Selection::new(implementation.owner, captures, List::EMPTY),
                )?;
                arguments = self
                    .checker
                    .typed
                    .types
                    .arguments
                    .get(applied.arguments)
                    .to_vec();
            }
            (method, arguments)
        };
        arguments.extend(self.method_value_arguments(site, candidate)?);
        self.checker.references.insert(site, candidate);
        self.record_path_binding(site, candidate);
        let callable = self.specialize_associated_item(site, candidate, &mut arguments)?;
        Ok(Value::new(callable))
    }

    fn lexical_item(
        &mut self,
        site: Site,
        selection: LexicalSelection,
        prefix: Option<Site>,
        result_hint: Option<Term>,
        receiver: Option<(Site, &mut SelectedReceiver)>,
    ) -> Result<Value> {
        match selection {
            LexicalSelection::Exact(selection) => {
                if let Some((source, receiver)) = receiver {
                    let original = selection.goal.subject.into();
                    let subject = self.trait_receiver_input(
                        source,
                        selection.declaration,
                        original,
                        receiver.borrow.is_none(),
                    )?;
                    if subject != original {
                        self.check_method_access(site, selection.declaration)?;
                        let mut goal =
                            Goal::from_application(&self.checker.typed.types, selection.goal);
                        goal.subject = subject;
                        return self.trait_declaration_item(
                            site,
                            selection.declaration,
                            goal,
                            None,
                            (false, result_hint),
                            Some(receiver),
                        );
                    }
                }
                self.trait_item(
                    site,
                    selection,
                    prefix.map(|source| (source, false)),
                    result_hint,
                )
            }
            LexicalSelection::Inferred {
                declaration,
                definition,
                mut subject,
                autoref,
            } => {
                if let Some(mutable) = autoref {
                    let region = self.region_var(site, RegionOrigin::Inference);
                    subject = self.scratch.terms.structure(
                        &mut self.checker.typed.types,
                        Shape::Reference(mutable, region, subject),
                        &[],
                    );
                } else if let Some((source, receiver)) = &receiver {
                    subject = self.trait_receiver_input(
                        *source,
                        declaration,
                        subject,
                        receiver.borrow.is_none(),
                    )?;
                }
                let mut goal = self.inferred_trait_goal(site, definition, subject, &[], &[])?;
                if goal.arguments.len() == 1
                    && let Some(ty) = subject.concrete()
                    && matches!(self.checker.typed.types.get(ty), Shape::Primitive(_))
                    && self
                        .checker
                        .builtin_comparison_scalar(definition, ty, Some(ty))
                    && !self
                        .checker
                        .has_comparison_source_candidates(definition, ty)
                {
                    goal.arguments[0] = Argument::Type(subject);
                }
                self.trait_declaration_item(
                    site,
                    declaration,
                    goal,
                    prefix.map(|source| (Some(source), false)),
                    (false, result_hint),
                    receiver.map(|(_, receiver)| receiver),
                )
            }
        }
    }

    pub(super) fn implicit_trait_value(
        &mut self,
        site: Site,
        prefix: Site,
        method: Site,
        subject: Term,
    ) -> Result<Option<Value>> {
        let Some(name) = self.method_name(method) else {
            return Ok(None);
        };
        let mut unavailable = None;
        if let Some(known) = self.scratch.terms.root(subject).concrete()
            && let Some(choice) = self.bound_path(site, known, name, &mut unavailable)?
        {
            return self
                .bound_trait_item(site, choice, Some(prefix), None)
                .map(Some);
        }
        let candidates = self.checker.trait_visibility.candidates(
            self.checker.graph,
            &self.checker.typed.traits,
            site,
            name,
        )?;
        let len = self.checker.trait_visibility.get(candidates).len();
        let mut selected = None;
        for index in 0..len {
            let definition = self.checker.trait_visibility.get(candidates)[index];
            let Some(&declaration) = self
                .checker
                .typed
                .traits
                .method_names
                .get(&(definition, name))
            else {
                continue;
            };
            let Some(choice) = self.path_implementation(site, subject, definition, declaration)?
            else {
                continue;
            };
            if self.library_method_unavailable(declaration, site) {
                unavailable.get_or_insert(declaration);
            } else if selected.replace(choice).is_some() {
                return Err(self
                    .checker
                    .error(site, "multiple applicable trait methods"));
            }
        }
        let Some(chosen) = selected else {
            if let Some(method) = unavailable {
                self.check_method_availability(site, method)?;
            }
            return Ok(None);
        };
        if self.scratch.closure_body && self.checker.for_lowir && self.direct_callee == Some(site) {
            self.trait_constructor_regions(prefix, subject, &chosen);
        }
        let value = self.lexical_item(site, chosen, Some(prefix), None, None)?;
        if self.checker.listing.semantics
            && matches!(self.checker.syntax(prefix), Syntax::Applied(..))
        {
            // A written nominal application can fix the method item's Self
            // before any operand supplies inference constraints.
            self.known_method_subject(site, value.term)?;
        }
        Ok(Some(value))
    }

    /// In `View::build(arg)` the path opens the lifetimes of `View`
    /// before trait lookup knows that the method returns `Self`. Give
    /// these elided lifetimes the same output proof as an inherent
    /// constructor. The call still checks all argument outlives bounds.
    fn trait_constructor_regions(
        &mut self,
        prefix: Site,
        subject: Term,
        selected: &LexicalSelection,
    ) {
        let (_, Some(Shape::Aggregate(_, _, regions, _))) = self.shape(subject) else {
            return;
        };
        let (method, definition, _) = selected.origin();
        let types = &self.checker.typed.types;
        let [first @ Region::Pending(_), ..] = types.region_lists.get(regions) else {
            return;
        };
        let formal = self.checker.typed.traits.identities[&definition].subject;
        if !matches!(types.get(formal), Shape::Parameter(param, _) if self.output_type_parameter(method) == Some(param))
        {
            return;
        }
        // The prefix opened these slots in order just before lookup.
        // Stop at its first slot and leave written arguments alone.
        for fact in self.checker.typed.regions.iter_mut().rev() {
            if let RegionFact::Variable {
                body,
                source,
                region,
                origin,
            } = fact
                && *body == self.regions.root
            {
                if *source == prefix && matches!(origin, RegionOrigin::Inference) {
                    *origin = RegionOrigin::ResultArgument;
                }
                if region == first {
                    break;
                }
            }
        }
    }

    pub(super) fn check_missing_trait_method(&self, site: Site) -> Result<()> {
        if self
            .method_name(site)
            .is_some_and(|name| self.checker.trait_visibility.declares(name))
        {
            return Err(self
                .checker
                .error(site, "no applicable trait method for this prefix"));
        }
        Ok(())
    }

    pub(super) fn check_associated_qualifiers(
        &self,
        mut qualifiers: impl Iterator<Item = Site>,
    ) -> Result<()> {
        if let Some(qualifier) = qualifiers
            .find(|&qualifier| matches!(self.checker.syntax(qualifier), Syntax::Applied(..)))
        {
            return Err(self.checker.error(
                qualifier,
                "generic arguments require the type or method segment",
            ));
        }
        Ok(())
    }

    pub(super) fn known_method_subject(
        &mut self,
        site: Site,
        subject: Term,
    ) -> Result<Option<TypeId>> {
        self.scratch
            .terms
            .finish_known(&mut self.checker.typed.types, subject)
            .map_err(|failure| self.checker.error(site, failure.message()))
    }

    /// Selects a lexical trait's item for a type-relative path. An inferred
    /// Self, as in `<_>::make()`, has no inherent or bound candidates and
    /// cannot rule a trait out: every trait in scope declaring the name
    /// applies, with Self and the trait's arguments left to inference.
    fn path_implementation(
        &mut self,
        site: Site,
        subject: Term,
        definition: DefId,
        declaration: DefId,
    ) -> Result<Option<LexicalSelection>> {
        let root = self.scratch.terms.root(subject);
        if self.scratch.terms.variable_class(root) != Some(Class::Any) {
            return self.lexical_implementation(site, subject, definition, declaration);
        }
        self.spend_method_candidate(site)?;
        Ok(Some(LexicalSelection::Inferred {
            declaration,
            definition,
            subject: root,
            autoref: None,
        }))
    }

    pub(super) fn lexical_implementation(
        &mut self,
        site: Site,
        subject: Term,
        definition: DefId,
        declaration: DefId,
    ) -> Result<Option<LexicalSelection>> {
        self.spend_method_candidate(site)?;
        let (root, shape) = self.shape(subject);
        let Some(shape) = shape else {
            return match self.scratch.terms.variable_class(root) {
                Some(Class::Integer | Class::Float) => {
                    self.probe_lexical(site, definition, declaration, root, None)
                }
                _ => Ok(None),
            };
        };
        // An opaque receiver can name the trait before its captured
        // arguments are known. Keep those arguments open for the method
        // call and let the normal trait proof check the application.
        let declared_bound = if self.checker.for_lowir
            && root.concrete().is_none()
            && let Shape::Opaque(id, ..) = shape
        {
            let opaque = self.checker.typed.opaque_by_id(id);
            opaque.bounds.iter().any(|&(_, predicate)| {
                matches!(predicate, Predicate::Trait(bound)
                    if bound.definition == definition && bound.subject == opaque.application)
            })
        } else {
            false
        };
        if declared_bound
            || matches!(shape, Shape::Generator(..)) && self.checker.generator_iterator(definition)
        {
            return Ok(Some(LexicalSelection::Inferred {
                declaration,
                definition,
                subject: root,
                autoref: None,
            }));
        }
        if matches!(shape, Shape::Coroutine(..))
            && self
                .checker
                .graph
                .role(crate::names::source_bindings::Role::Coroutine)
                == Some(definition)
        {
            return self.probe_lexical(site, definition, declaration, root, None);
        }
        let known = self.known_method_subject(site, root)?;
        self.prepare_trait_assumptions()?;
        if let Some(subject) = known {
            self.checker
                .demand_impls_for_subject(site, definition, subject)?;
        } else if self.checker.metadata_work.is_some() {
            self.checker
                .demand_impls_for_shape(site, definition, Some(shape))?;
        }
        let traits = &self.checker.typed.traits;
        let choices = known
            .and_then(|ty| traits.by_subject.get(&(definition, ty)))
            .map_or(&[][..], Vec::as_slice);
        let assumptions = &self.scratch.trait_work.assumptions;
        if let Some(subject) = known
            && assumptions.matching(definition).is_empty()
        {
            let has_open = traits.has_open_header(&self.checker.typed.types, definition, subject);
            let comparison = self
                .checker
                .builtin_comparison_scalar(definition, subject, None);
            if comparison || !has_open && choices.is_empty() {
                // An associated type can acquire the trait from its
                // contract. A nominal with an open lifetime, such as
                // Wrapper<dyn Trait>, can match a fixed 'static header
                // even though its interned subject differs.
                if matches!(shape, Shape::Projection(..))
                    || !comparison
                        && self.checker.typed.types.has_regions(subject)
                        && traits.has_concrete_header(
                            &self.checker.typed.types,
                            definition,
                            subject,
                        )
                {
                    return self.probe_lexical(site, definition, declaration, root, None);
                }
                let structural = if self.checker.graph.iteration_trait(definition).is_some()
                    || matches!(shape, Shape::Future(..))
                        && self
                            .checker
                            .graph
                            .role(crate::names::source_bindings::Role::Future)
                            == Some(definition)
                    || self
                        .checker
                        .graph
                        .clone_hook
                        .as_ref()
                        .is_some_and(|header| header.definition == definition)
                    || self
                        .checker
                        .source_product_trait_fields(Application {
                            definition,
                            subject,
                            arguments: List::EMPTY,
                            lifetimes: List::EMPTY,
                        })
                        .is_some()
                    || !comparison
                        && self
                            .checker
                            .graph
                            .comparison
                            .as_ref()
                            .and_then(|header| header.trait_kind(definition))
                            .is_some()
                        && matches!(
                            self.checker.typed.types.get(subject),
                            Shape::Reference(..)
                                | Shape::Array(..)
                                | Shape::DependentArray(..)
                                | Shape::Slice(..)
                        ) {
                    let mut goal = self.inferred_trait_goal(site, definition, root, &[], &[])?;
                    if !goal.arguments.is_empty() {
                        goal.arguments[0] = Argument::Type(root);
                    }
                    matches!(self.prove_body_trait(site, &goal)?, Outcome::Proven(_))
                } else {
                    false
                };
                return Ok((comparison
                    || structural
                    || self.checker.builtin_copy_trait(definition, subject)
                    || self.checker.builtin_operator_receiver(definition, subject))
                .then_some(LexicalSelection::Inferred {
                    declaration,
                    definition,
                    subject: root,
                    autoref: None,
                }));
            }
            let identity = traits.identities[&definition];
            if let [index] = choices
                && (!has_open
                    || matches!(
                        (identity.lifetimes, identity.arguments),
                        (List::EMPTY, List::EMPTY)
                    ))
            {
                let implementation = traits.implementations[*index as usize];
                if implementation.universals == 0
                    && !self
                        .checker
                        .graph
                        .policy_flag(implementation.owner, crate::names::api_policy::NEGATIVE)
                    && !self.checker.parameterized(implementation.owner)
                    && self
                        .checker
                        .owner_predicates(implementation.owner)
                        .is_empty()
                    && !self
                        .checker
                        .typed
                        .associated
                        .header_inputs
                        .contains_key(&implementation.owner)
                {
                    return Ok(Some(LexicalSelection::Exact(TraitSelection {
                        declaration,
                        goal: implementation.application,
                        implementation,
                        arguments: Vec::new(),
                    })));
                }
            }
            if identity.lifetimes == List::EMPTY && identity.arguments == List::EMPTY {
                let goal = Application {
                    subject,
                    ..identity
                };
                if let Some((implementation, arguments)) =
                    self.checker.select_trait_implementation(site, goal)?
                    && !self
                        .checker
                        .typed
                        .associated
                        .header_inputs
                        .contains_key(&implementation.owner)
                    && self
                        .checker
                        .owner_predicates(implementation.owner)
                        .is_empty()
                {
                    return Ok(Some(LexicalSelection::Exact(TraitSelection {
                        declaration,
                        goal,
                        implementation,
                        arguments,
                    })));
                }
            }
        }
        self.probe_lexical(site, definition, declaration, subject, None)
    }

    fn probe_lexical(
        &mut self,
        site: Site,
        definition: DefId,
        declaration: DefId,
        subject: Term,
        autoref: Option<bool>,
    ) -> Result<Option<LexicalSelection>> {
        self.prepare_trait_assumptions()?;
        let work = &mut self.scratch.trait_work;
        let witness_base = self
            .checker
            .graph
            .has_source_sysroot()
            .then_some(self.regions.next);
        let possible = work.proof.probe_method(
            (self.checker, site, &mut self.scratch.terms),
            &work.assumptions,
            definition,
            (subject, autoref),
            witness_base,
        )?;
        Ok(possible.then_some(LexicalSelection::Inferred {
            declaration,
            definition,
            subject,
            autoref,
        }))
    }

    /// Selects the applicable inherent candidate of `key`. An applicable
    /// library method whose feature is unavailable at `site` is passed over
    /// and kept in `unavailable`: a stable trait method or a later receiver
    /// step can still apply, and the error is reported only when none does.
    fn pick_inherent(
        &mut self,
        site: Site,
        actual: Option<Term>,
        key: (DefId, crate::names::NameId),
        (layers, deferred_subject): (Option<&[ReceiverLayer]>, bool),
        unavailable: &mut Option<DefId>,
    ) -> Result<(Option<DefId>, InherentMatch)> {
        let concrete = if let Some(actual) = actual.filter(|_| !deferred_subject) {
            self.known_method_subject(site, actual)?
        } else {
            None
        };
        let closed = concrete
            .and_then(|ty| declarations::receivers::closed_shape(&self.checker.typed.types, ty));
        let count = self.checker.inherent.names[&key].count(closed);
        if count != 0 {
            self.prepare_trait_assumptions()?;
        }
        let mut selected = None;
        let mut failure = InherentMatch::Incompatible;
        for index in 0..count {
            self.spend_method_candidate(site)?;
            let candidate = self.checker.inherent.names[&key].candidate(closed, index);
            if !self
                .checker
                .graph
                .allows(self.checker.graph.def(candidate).access, self.module)
            {
                continue;
            }
            if let Some(layers) = layers
                && !self.receiver_layers(site, candidate, layers)?
            {
                continue;
            }
            let implementation = self.checker.inherent.methods[&candidate];
            let target = self.checker.typed.definition_type(implementation)?;
            let outcome = if let Some(actual) = actual {
                if concrete == Some(target)
                    && !self.checker.parameterized(implementation)
                    && self.checker.owner_predicates(implementation).is_empty()
                {
                    InherentMatch::Applicable
                } else {
                    self.probe_inherent_candidate(site, implementation, actual)?
                }
            } else {
                InherentMatch::Applicable
            };
            if layers.is_none() {
                failure.record_unsatisfied(outcome);
            }
            if !matches!(outcome, InherentMatch::Applicable) {
                continue;
            }
            if self
                .checker
                .graph
                .unavailable_library_feature(candidate, site, None)
                .is_some()
            {
                unavailable.get_or_insert(candidate);
                continue;
            }
            if selected.replace(candidate).is_some() {
                let message = if layers.is_some() {
                    "multiple applicable methods for this receiver"
                } else {
                    "multiple applicable inherent methods"
                };
                return Err(self.checker.error(site, message));
            }
        }
        Ok((selected, failure))
    }

    fn infer_inherent_parameters(
        &mut self,
        source: Site,
        owner: DefId,
        lifetimes: &[Region],
        arguments: &[Argument],
    ) -> Result<()> {
        if !self
            .checker
            .typed
            .traits
            .inferred_impl_parameters
            .as_ref()
            .is_some_and(|plans| plans.contains_key(&owner))
        {
            return Ok(());
        }
        self.prepare_trait_assumptions()?;
        let work = &mut self.scratch.trait_work;
        work.proof.infer_associated_parameters(
            (self.checker, source, &mut self.scratch.terms),
            &work.assumptions,
            owner,
            lifetimes,
            arguments,
            &mut Vec::new(),
        )?;
        Ok(())
    }

    fn inherent_item(
        &mut self,
        site: Site,
        method: DefId,
        actual: Option<Term>,
        (retain_lifetimes, lookups): (bool, ReceiverLookups),
    ) -> Result<Term> {
        use super::super::declarations::generics::substitute::Substitute;
        use super::super::terms::Relation;
        self.check_method_availability(site, method)?;
        let implementation = self.checker.inherent.methods[&method];
        let capture = self.value_arguments(site, implementation, &[])?;
        let target = self.checker.typed.definition_type(implementation)?;
        let arity = self
            .checker
            .typed
            .contracts
            .arities
            .get(&implementation)
            .copied()
            .unwrap_or(0);
        let receiver = self.method_receiver_shape(method);
        let dot = match self.checker.syntax(site) {
            Syntax::MethodCall(_, _, arguments) | Syntax::GenericMethodCall(_, _, arguments) => {
                Some(arguments)
            }
            _ => None,
        };
        let by_value = dot.is_some() && matches!(receiver, Some((_, 0)));
        let shared = dot.is_some_and(|arguments| {
            receiver.is_some_and(|(ty, depth)| {
                depth != 0
                    && self.covariant_receiver(ty, depth)
                    && (depth > 1
                        || self.checker.for_lowir
                        || self.checker.graph.has_source_sysroot() && !arguments.is_empty()
                        || matches!(self.checker.typed.types.get(ty), Shape::Reference(false,
                            Region::Bound { depth: 0, index }, _) if index < arity))
            })
        });
        let inspect_receiver = self.checker.listing.semantics
            && by_value
            && arity != 0
            && !capture.is_empty()
            && matches!(self.checker.typed.types.get(target), Shape::Aggregate(_, _, regions, _)
            if {
                let regions = self.checker.typed.types.region_lists.get(regions);
                regions.len() == arity as usize
                    && super::super::regions::substitute::is_identity(regions)
            });
        // When an associated constructor returns Self without borrowing
        // through any input, the caller can choose its elided lifetime.
        let types = &self.checker.typed.types;
        let result_only = arity != 0
            && self.scratch.closure_body
            && self.checker.for_lowir
            && self.checker.graph.has_source_sysroot()
            && self.direct_callee == Some(site)
            && receiver.is_none()
            && self.checker.typed.definitions[method.index()].is_some_and(|item| {
                let Shape::Item(_, signature, ..) = types.get(item) else {return false};
                matches!(types.get(signature), Shape::Function { parameters, result, .. }
                    if result == target && types.lists.get(parameters).iter().all(|&ty| !types.has_regions(ty)))
            });
        let lifetimes: Vec<_> = (0..arity)
            .map(|_| {
                self.region_var(
                    site,
                    if result_only {
                        RegionOrigin::ResultArgument
                    } else if inspect_receiver || retain_lifetimes {
                        RegionOrigin::ItemArgument
                    } else {
                        RegionOrigin::Inference
                    },
                )
            })
            .collect();
        let mut value_lifetimes = None;
        if actual.is_some() || self.checker.typed.types.has_regions(target) {
            if inspect_receiver {
                self.checker.retain_receiver_field_schema(site, target)?;
            }
            let target = self.inherent_target(target, &lifetimes);
            if inspect_receiver {
                self.checker.prepare_scoped_application(target)?;
            }
            let generics = &self.checker.generics;
            let terms = &mut self.scratch.terms;
            let types = &mut self.checker.typed.types;
            let mut pending = Vec::new();
            let mut substitute = Substitute::new(types, terms, self.checker.graph, site, |def| {
                generics.argument(implementation, &capture, def)
            });
            if substitute.types().contains_projection(target) {
                substitute = substitute.collect_projections(&mut pending);
            }
            let pattern = substitute.apply(target)?;
            if let Some(actual) = actual {
                let regions = actual
                    .concrete()
                    .is_none_or(|ty| self.checker.typed.types.has_regions(ty));
                if (by_value || shared) && regions {
                    // A borrowed operand can constrain the same type
                    // argument as a shared receiver. Leave its regions open
                    // here. The receiver coercion still checks variance.
                    let first = self.regions.next.get();
                    self.prepare_region_holes(
                        actual,
                        pattern,
                        site,
                        regions::InputRegions::Receiver,
                    )?;
                    if self.checker.for_lowir
                        && first < self.regions.next.get()
                        && self.has_callback_receiver(method)
                    {
                        let regions = self
                            .scratch
                            .callback_receiver_regions
                            .get_or_insert_with(Box::default);
                        for slot in first..self.regions.next.get() {
                            regions.insert(
                                NonZeroU32::new(slot).ok_or(Missing("nonzero method slot"))?,
                                None,
                            );
                        }
                    }
                    self.relate(actual, pattern, Relation::Coerce, site)?;
                    if inspect_receiver
                        && let Some(actual) = self.known_method_subject(site, actual)?
                    {
                        value_lifetimes = Some((target, actual));
                    }
                } else {
                    self.relate(pattern, actual, Relation::TraitEqual, site)?;
                    if self.checker.for_lowir && arity != 0 && self.has_callback_receiver(method) {
                        self.retain_callback_receiver_regions(&lifetimes);
                    }
                    self.checker
                        .typed
                        .regions
                        .extend(
                            self.scratch
                                .terms
                                .region_pairs
                                .iter()
                                .map(|&(left, right)| {
                                    RegionFact::equality(
                                        self.regions.root,
                                        self.regions.root,
                                        left,
                                        right,
                                    )
                                }),
                        );
                }
            }
            let pattern = self.resolve_call_projections(
                site,
                pattern,
                pending,
                false,
                super::super::declarations::traits::projections::ProjectionInputs::Fixed,
            )?;
            if self.checker.typed.types.has_regions(target) {
                self.scratch.inferred_well_formed.push((site, pattern));
            }
        }
        self.infer_inherent_parameters(site, implementation, &lifetimes, &capture)?;
        let mut arguments = capture;
        arguments.extend(self.method_value_arguments(site, method)?);
        let retain_lifetimes = retain_lifetimes
            || !lifetimes.is_empty()
                && self.checker.for_lowir
                && self.checker.graph.def(method).site.is_none()
                && self.checker.graph.portable_declaration(method);
        let item = self.specialize_associated_capture(
            site,
            method,
            &mut arguments,
            &lifetimes,
            (false, None, retain_lifetimes),
        )?;
        // Publish the caller's receiver, the instantiated signature and the
        // preceding lookup shapes before retaining the selected impl's input.
        let value_lifetimes = value_lifetimes
            .map(|(target, actual)| {
                self.open_inherent_value_receiver(site, actual)
                    .map(|actual| (target, actual))
            })
            .transpose()?;
        if value_lifetimes.is_some() || lookups.first.is_some() {
            let Some(Shape::Item(_, signature, ..)) = self.shape(item).1 else {
                unreachable!();
            };
            self.known_method_subject(site, signature)?;
            lookups.retain(self);
        }
        if let Some((target, actual)) = value_lifetimes {
            self.retain_inherent_value_lifetimes(site, target, actual)?;
        }
        Ok(item)
    }

    fn retain_callback_receiver_regions(&mut self, lifetimes: &[Region]) {
        let Region::Pending(first) = lifetimes[0] else {
            unreachable!()
        };
        for &(left, right) in &self.scratch.terms.region_pairs {
            if let (Region::Pending(alias), Region::Bound { depth: 0, index }) = (left, right)
                && (alias.get().wrapping_sub(first.get()) as usize) < lifetimes.len()
            {
                // These slots are fresh for the impl and already equated to
                // the receiver by invariant type matching in the caller.
                self.scratch
                    .callback_receiver_regions
                    .get_or_insert_with(Box::default)
                    .entry(alias)
                    .or_insert(NonZeroU32::new(index + 1));
            }
        }
    }

    fn has_callback_receiver(&self, method: DefId) -> bool {
        use super::super::regions::Predicate;
        let checker = &self.checker;
        checker.parameterized(method) && checker.owner_predicates(method).iter().any(|&(_, predicate)| {
            let predicate = match predicate {
                Predicate::ForAll(id) => checker.typed.quantified(id).predicate,
                predicate => predicate,
            };
            matches!(predicate, Predicate::Trait(bound) if checker.graph.call_trait(bound.definition).is_some()
                || checker.graph.source_call_trait(bound.definition))
        })
    }

    fn impl_with_unused_lifetimes(&mut self, method: DefId) -> Option<TypeId> {
        let owner = self.checker.inherent.methods[&method];
        let typed = &self.checker.typed;
        let count = typed.contracts.arities.get(&owner).copied().unwrap_or(0) as usize;
        if count == 0 || self.checker.parameterized(owner) {
            return None;
        }
        let target = typed.definitions[owner.index()]?;
        if !matches!(typed.types.get(target), Shape::Aggregate(_, _, regions, List::EMPTY)
            if regions != List::EMPTY)
        {
            return None;
        }
        let regions = &self.scratch.region_types.summary(typed, target).free;
        (count
            > regions
                .iter()
                .filter(|region| matches!(region, Region::Bound { depth: 0, .. }))
                .count())
        .then_some(target)
    }

    fn open_inherent_value_receiver(&mut self, site: Site, actual: TypeId) -> Result<TypeId> {
        let Shape::Aggregate(_, _, input, _) = self.checker.typed.types.get(actual) else {
            return Ok(actual);
        };
        let has_universal = self
            .checker
            .typed
            .types
            .region_lists
            .get(input)
            .iter()
            .any(|r| matches!(r, Region::Bound { depth: 0, .. }));
        if has_universal {
            self.retain_universal_aliases(site);
        }
        self.inherent_receiver_context(actual)
    }

    fn retain_inherent_value_lifetimes(
        &mut self,
        site: Site,
        target: TypeId,
        actual: TypeId,
    ) -> Result<()> {
        let (
            Shape::Aggregate(_, _, expected, _),
            Shape::Aggregate(owner, nominal, input, arguments),
        ) = (
            self.checker.typed.types.get(target),
            self.checker.typed.types.get(actual),
        )
        else {
            return Ok(());
        };
        let input = self.open_nominal_regions(site, input, &[], (site, RegionOrigin::Inference))?;
        let lookup = self
            .checker
            .typed
            .types
            .intern(Shape::Aggregate(owner, nominal, input, arguments));
        self.checker.prepare_scoped_application(lookup)?;
        let types = &self.checker.typed.types;
        for (&left, &right) in types
            .region_lists
            .get(expected)
            .iter()
            .zip(types.region_lists.get(input))
        {
            if left != right {
                self.checker.typed.regions.push(RegionFact::equality(
                    self.regions.root,
                    site,
                    left,
                    right,
                ));
            }
        }
        Ok(())
    }

    fn inherent_target(&mut self, target: TypeId, lifetimes: &[Region]) -> TypeId {
        if lifetimes.is_empty() {
            return target;
        }
        let substitute = &mut self.scratch.substitutions;
        substitute.reset();
        substitute.apply(
            &mut self.checker.typed.types,
            target,
            0,
            &Substitution {
                arguments: lifetimes,
                captures: &[],
                remove_binder: true,
            },
        )
    }

    pub(super) fn dot_call(
        &mut self,
        site: Site,
        receiver_site: Site,
        name: Option<crate::names::NameId>,
        arguments: Children,
        (hint, reachable): (Option<Term>, bool),
    ) -> Result<Value> {
        let context = (self.call_expectation(hint), reachable);
        let previous = self.direct_receiver.take();
        self.direct_receiver = self.checker.listing.semantics.then(|| ReceiverContext {
            source: self.transparent(receiver_site),
            constructor: None,
            method: name,
            argument_borrows: None,
            call: site.node,
            owned_constructor: false,
        });
        let place_scope = self.begin_place_demand(receiver_site, false);
        let actual = self.expression_in_context(receiver_site, None, context.1, true);
        let lookup = std::mem::replace(&mut self.direct_receiver, previous);
        let receiver_constructor = lookup
            .as_ref()
            .and_then(|context| context.constructor)
            .or_else(|| self.local_receiver_constructor(receiver_site));
        let actual = actual?;
        if self.is_never(actual.term) {
            self.finish_place_demand(place_scope, false)?;
            return Ok(actual);
        }
        let mut misses = ProbeMisses::default();
        let first = u32::try_from(self.scratch.deref_steps.len())?;
        let selected = if let Some(name) = name {
            self.select_method_receiver(
                site,
                receiver_site,
                name,
                (actual, receiver_constructor, context.1),
                &mut misses,
            )?
        } else {
            None
        };
        let deref_steps = first..u32::try_from(self.scratch.deref_steps.len())?;
        let overloaded = !deref_steps.is_empty();
        let Some((selection, mut receiver)) = selected else {
            if let Some(method) = misses.unavailable {
                self.check_method_availability(site, method)?;
            }
            let message = if let Some(name) = name
                && self.shape(actual.term).1.is_none()
                && self.visible_trait_receiver(site, name)?
            {
                super::super::declarations::traits::UNSATISFIED
            } else if name.is_some_and(|name| self.assignment_method_before_demand(site, name))
                && matches!(self.shape(actual.term).1, Some(Shape::Primitive(_)))
            {
                "receiver has no inherent nominal method"
            // Unrelated method signatures can import traits. Whether those
            // signatures were opened must not change a missing-name error.
            } else if !misses.inherent_mismatch
                && self.checker.graph.metadata.is_some()
                && let (_, Some(Shape::Aggregate(owner, ..)), _) =
                    self.project_references(actual.term)?
                && self.checker.graph.def(owner).site.is_none()
                && match name {
                    Some(name) => !self.visible_trait_receiver(site, name)?,
                    None => true,
                }
            {
                "no inherent method with this name"
            } else if misses.inherent_mismatch
                || self.checker.typed.traits.identities.is_empty()
                    && !self.checker.graph.has_comparison_methods()
            {
                "no applicable inherent method for this receiver"
            } else {
                "no applicable method for this receiver"
            };
            return Err(self.checker.error(site, message));
        };
        self.finish_place_demand(place_scope, receiver.borrow == Some(true))?;
        if !overloaded && receiver.dereferences == 0 && receiver.borrow.is_some() {
            self.check_static_reference(receiver_site, receiver_site)?;
        }
        if !overloaded
            && receiver.borrow.is_none()
            && receiver.borrow_term.is_none()
            && receiver.inspection == ReceiverInspection::Immediate
            && receiver.lifetimes == ReceiverLifetimes::Ordinary
            && self.has_capture_place(receiver_site)
            && self.captures_shared_receiver(&selection)
            && let Some(Shape::Reference(false, _, referent)) = self.shape(receiver.base).1
            && let Some(dereferences) = receiver.dereferences.checked_add(1)
        {
            // Use the shared reference's referent as the receiver. This
            // exposes the last shared dereference to capture selection.
            receiver.base = referent;
            receiver.dereferences = dereferences;
            receiver.borrow = Some(false);
        }
        let capture_access = match receiver.borrow {
            Some(true) => super::closure::CaptureAccess::Mutable,
            Some(false) => super::closure::CaptureAccess::Read,
            None => super::closure::CaptureAccess::Consume,
        };
        if !overloaded {
            self.capture_receiver_access(
                site,
                receiver_site,
                actual.term,
                u32::from(receiver.dereferences),
                capture_access,
            )?;
        } else if let DerefStep::OwnedBox { references, .. } =
            self.scratch.deref_steps[first as usize]
        {
            let owned_chain = receiver.dereferences == 0
                && deref_steps.clone().skip(1).all(|step| {
                    matches!(
                        self.scratch.deref_steps[step as usize],
                        DerefStep::OwnedBox { references: 0, .. }
                    )
                });
            let access = if !owned_chain && receiver.borrow.is_none() {
                super::closure::CaptureAccess::Read
            } else {
                capture_access
            };
            self.capture_owned_deref_receiver(
                site,
                receiver_site,
                actual.term,
                references,
                receiver.base,
                access,
            )?;
        }
        let owned_constructor = lookup
            .as_ref()
            .is_some_and(|context| context.owned_constructor);
        let borrows = lookup.and_then(|context| context.argument_borrows);
        if receiver.inspection == ReceiverInspection::OpaqueLookup
            || owned_constructor
                && receiver.borrow.is_none()
                && matches!(
                    selection,
                    MethodSelection::Trait(LexicalSelection::Inferred { .. })
                )
        {
            receiver.argument_borrows = borrows;
        } else {
            self.publish_call_argument_borrows(borrows)?;
        }
        if self.checker.listing.semantics
            && receiver.dereferences != 0
            && !receiver.borrows_reference_self()
        {
            self.known_method_subject(site, actual.term)?;
        }
        self.open_captured_family_receiver(site, &selection, &mut receiver)?;
        let callable = self.dot_callable(
            site,
            receiver_site,
            actual,
            selection,
            &mut receiver,
            context.0,
        )?;
        let method_index = self.scratch.method_calls.len();
        let value = self.call_value(
            site,
            site,
            callable,
            arguments,
            context,
            super::call::CallForm::Method(receiver, receiver_constructor, deref_steps.clone()),
        )?;
        if receiver.inspection == ReceiverInspection::AssociatedOutput
            && let Some(Shape::Opaque(id, _, regions, arguments)) = self.shape(receiver.base).1
            && self.mixed_borrowed_opaque_capture(id, regions, arguments)
            && let Some(invocation) = self.scratch.method_calls.get(method_index)
        {
            // The selected signature precedes the actual borrow of this
            // opaque receiver. Publish both before visiting the next call.
            self.known_method_subject(site, invocation.actual)?;
        }
        if self.scratch.selection.track_borrow_origins
            && (overloaded || receiver.dereferences != 0)
            && receiver.borrow.is_some()
            && let Some(invocation) = self.scratch.method_calls.get(method_index)
            && invocation.source == site
        {
            self.retain_receiver_borrow_origin(
                site,
                actual.term,
                invocation.actual,
                (deref_steps, receiver.dereferences),
            )?;
        }
        if self.checker.listing.semantics && receiver.unsize && receiver.borrow_term.is_some() {
            // Keep the wide Self and its witness ahead of the final array
            // lookup shape. The ordinary call keeps the actual borrow.
            self.prove_ready_dispatch(site)?;
            let base = self.scratch.terms.root(receiver.base);
            self.retain_receiver_shape(base, true);
        }
        Ok(value)
    }

    fn dot_callable(
        &mut self,
        site: Site,
        receiver_site: Site,
        actual: Value,
        selection: MethodSelection,
        receiver: &mut SelectedReceiver,
        hint: Option<Term>,
    ) -> Result<Value> {
        Ok(match selection {
            MethodSelection::Inherent {
                method,
                subject,
                lookups,
            } => {
                let callable = self.inherent_item(site, method, Some(subject), (false, lookups))?;
                self.record_path_binding(site, method);
                Value {
                    term: callable,
                    ..actual
                }
            }
            MethodSelection::Trait(mut selection) => {
                if let ReceiverInspection::OpaqueDefault(result) = receiver.inspection
                    && let LexicalSelection::Exact(choice) = &selection
                {
                    let region = self.open_default_opaque_receiver(
                        site,
                        choice.goal,
                        choice.declaration,
                        result,
                    )?;
                    receiver.lifetimes = ReceiverLifetimes::OpenedAssociated(region);
                }
                if let LexicalSelection::Inferred {
                    subject, autoref, ..
                } = &mut selection
                    && let Some(mutable) = *autoref
                    && receiver.borrow == Some(mutable)
                    && (receiver.unsize || receiver.base == *subject)
                {
                    // Value-form reference Self uses the receiver borrow's
                    // lifetime even when its referent is the unsized slice.
                    *subject = self.borrow_reference_self(site, receiver, *subject, mutable);
                    *autoref = None;
                }
                let result_hint = hint.filter(|_| self.checker.listing.semantics);
                let mut value = self.lexical_item(
                    site,
                    selection,
                    None,
                    result_hint,
                    Some((receiver_site, receiver)),
                )?;
                self.publish_call_argument_borrows(receiver.argument_borrows.take())?;
                value.diverges = actual.diverges;
                value
            }
            MethodSelection::Bound(choice) => {
                if self.checker.listing.semantics
                    && receiver.dereferences != 0
                    && receiver.borrow.is_some()
                {
                    let lifetimes = choice.fixed_lifetimes();
                    if lifetimes != List::EMPTY {
                        receiver.lifetimes = ReceiverLifetimes::Bound(lifetimes);
                    }
                }
                let scoped = (receiver.inspection.quantified()
                    || matches!(
                        receiver.inspection,
                        ReceiverInspection::OpaqueProducer
                            | ReceiverInspection::OpaqueLookup
                            | ReceiverInspection::OpaqueBodyCall
                    ))
                .then_some(receiver);
                let mut value = self.bound_trait_item(site, choice, None, scoped)?;
                value.diverges = actual.diverges;
                value
            }
            MethodSelection::BuiltinInherent(subject, method) => Value {
                term: self.builtin_method_item(site, subject, method)?,
                ..actual
            },
        })
    }

    fn captures_shared_receiver(&self, selection: &MethodSelection) -> bool {
        let declaration = match selection {
            MethodSelection::Inherent { .. } => return true,
            MethodSelection::Trait(choice) => choice.origin().0,
            MethodSelection::Bound(choice) => choice.declaration,
            MethodSelection::BuiltinInherent(..) => return false,
        };
        self.method_receiver_shape(declaration)
            .is_some_and(|(_, depth)| depth != 0)
    }

    fn open_captured_family_receiver(
        &mut self,
        site: Site,
        selection: &MethodSelection,
        receiver: &mut SelectedReceiver,
    ) -> FactResult<()> {
        if receiver.inspection != ReceiverInspection::BorrowedFamily
            || !matches!(self.checker.syntax(site), Syntax::MethodCall(..))
            || receiver.lifetimes != ReceiverLifetimes::Ordinary
        {
            return Ok(());
        }
        let MethodSelection::Trait(LexicalSelection::Exact(choice)) = selection else {
            return Ok(());
        };
        if choice.arguments.is_empty()
            || self
                .checker
                .typed
                .contracts
                .signatures
                .get(&choice.declaration)
                .is_some_and(|signature| !signature.early.is_empty())
        {
            return Ok(());
        }
        let Some((_, binders)) = self.checker.borrowed_family_method(choice.declaration) else {
            return Ok(());
        };
        // Lookup already selected the closed parent. Reserve the invocation
        // lifetimes before forming the result in its own quantified scope.
        self.open_call_binders(site, binders);
        let slots = self
            .checker
            .typed
            .types
            .region_lists
            .intern(&self.scratch.call_binders);
        let region = self.region_var(site, RegionOrigin::ExpressionBorrow);
        let borrow = Shape::Reference(
            receiver.borrow.ok_or(Missing("receiver borrow"))?,
            region,
            receiver.base,
        );
        receiver.borrow_term = Some(self.scratch.terms.defer_structure(borrow, &[]));
        receiver.inspection = ReceiverInspection::CapturedFamily(slots);
        self.scratch.local_projections.preopen_family_call(site);
        Ok(())
    }

    fn trait_receiver_input(
        &mut self,
        source: Site,
        declaration: DefId,
        subject: Term,
        unborrowed: bool,
    ) -> Result<Term> {
        let crate_data = &self.checker.typed;
        let terms = &self.scratch.terms;
        let root = terms.find_root(subject);
        // A tuple receiver can contain independent borrows. In
        // (key(a), a).cmp(&(key(b), b)), both operands can shorten to a
        // common Self without either input outliving the other.
        let open_tuple = match terms.shape(&crate_data.types, root) {
            Some(Shape::Tuple(fields)) if root.concrete().is_none() => Some(fields),
            Some(Shape::Aggregate(..) | Shape::Tuple(_))
                if root
                    .concrete()
                    .is_some_and(|ty| crate_data.types.has_regions(ty)) =>
            {
                None
            }
            _ => return Ok(subject),
        };
        let result_input = unborrowed
            && crate_data
                .traits
                .results
                .as_ref()
                .is_some_and(|results| results.method_shares_result_input(declaration));
        let covariant = self
            .method_receiver_shape(declaration)
            .is_some_and(|(ty, depth)| self.covariant_receiver(ty, depth));
        if !(result_input || covariant && self.trait_receiver_has_context(declaration)) {
            return Ok(subject);
        }
        if let Some(fields) = open_tuple {
            // An unsuffixed key can still be open. Preserve its inference
            // variable while shortening the known fields of the tuple.
            let count = self
                .scratch
                .terms
                .list_len(&self.checker.typed.types, root, fields);
            let mut inputs = Vec::new();
            for index in 0..count {
                let terms = &self.scratch.terms;
                let types = &self.checker.typed.types;
                let field = terms.list_child(types, root, fields, index);
                if let Some(ty) = terms.find_root(field).concrete()
                    && types.has_regions(ty)
                {
                    if inputs.is_empty() {
                        inputs.reserve(count);
                        inputs.extend((0..index).map(|i| terms.list_child(types, root, fields, i)));
                    }
                    inputs.push(self.fresh_operand_regions(source, ty)?.into());
                } else if !inputs.is_empty() {
                    inputs.push(field);
                }
            }
            return Ok(if inputs.is_empty() {
                subject
            } else {
                self.scratch
                    .terms
                    .defer_structure(Shape::Tuple(List::EMPTY), &inputs)
            });
        }
        // The selected trait's other inputs, conditions and result can constrain Self.
        // Compare the actual receiver to the inferred application afterward.
        let inferred = self.scratch.terms.variable(Class::Any);
        self.scratch.terms.mark_generic_argument(inferred);
        self.prepare_region_holes(subject, inferred, source, regions::InputRegions::Receiver)?;
        let inferred = self.scratch.terms.root(inferred);
        Ok(if inferred.concrete().is_some() {
            inferred
        } else {
            subject
        })
    }

    fn trait_receiver_has_context(&self, declaration: DefId) -> bool {
        if !self.checker.owner_predicates(declaration).is_empty() {
            return true;
        }
        let typed = &self.checker.typed;
        let Some(Shape::Item(_, signature, ..)) =
            typed.definitions[declaration.index()].map(|ty| typed.types.get(ty))
        else {
            return false;
        };
        let Shape::Function {
            parameters, result, ..
        } = typed.types.get(signature)
        else {
            return false;
        };
        // Opaque results retain their receiver in the capture pipeline.
        (!self.has_trait_opaque_result(declaration) && typed.types.has_parameters(result))
            || typed
                .types
                .lists
                .get(parameters)
                .iter()
                .skip(1)
                .any(|&input| typed.types.has_parameters(input))
    }

    fn covariant_receiver(&self, mut ty: TypeId, depth: u32) -> bool {
        let types = &self.checker.typed.types;
        for _ in 0..depth {
            let Shape::Reference(false, _, referent) = types.get(ty) else {
                return false;
            };
            ty = referent;
        }
        true
    }

    fn assignment_method_before_demand(&self, site: Site, name: crate::names::NameId) -> bool {
        let graph = self.checker.graph;
        self.checker.for_lowir
            && graph.assignments.iter().any(|header| {
                if graph.def(header.method).name != name || header.source.file != site.file {
                    return false;
                }
                let file = graph.modules.file(site.file);
                file.span(site.node).start < file.span(header.source.node).start
            })
    }

    fn visible_trait_receiver(&mut self, site: Site, name: crate::names::NameId) -> Result<bool> {
        let candidates = self.checker.trait_visibility.candidates(
            self.checker.graph,
            &self.checker.typed.traits,
            site,
            name,
        )?;
        Ok(self
            .checker
            .trait_visibility
            .get(candidates)
            .iter()
            .any(|&definition| {
                self.checker
                    .typed
                    .traits
                    .method_names
                    .get(&(definition, name))
                    .is_some_and(|&method| self.method_receiver_shape(method).is_some())
            }))
    }

    fn select_dot_receiver(
        &mut self,
        site: Site,
        actual: Term,
        name: crate::names::NameId,
        constructor: Option<Term>,
        misses: Option<&mut ProbeMisses>,
    ) -> Result<Option<(MethodSelection, SelectedReceiver)>> {
        if self.shape(actual).1.is_none() && self.checker.has_trait_predicates() {
            self.advance_callable_traits()?;
        }
        let root = self.scratch.terms.root(actual);
        let default = match self.scratch.terms.variable_class(root) {
            Some(Class::Integer) => Primitive::Integer(IntType::I32),
            Some(Class::Float) => Primitive::Float(FloatType::F64),
            _ => {
                return self.dot_selection(
                    site,
                    actual,
                    name,
                    (self.checker.listing.semantics, constructor),
                    InherentCandidates::Include,
                    misses,
                );
            }
        };
        let candidates = self.checker.trait_visibility.candidates(
            self.checker.graph,
            &self.checker.typed.traits,
            site,
            name,
        )?;
        if candidates == List::EMPTY {
            return Ok(None);
        }
        // Numeric inference supplies a finite set of primitive receiver heads.
        // Probe each compatible head for the in-scope trait methods. As in
        // rustc, the inherent methods of a head never apply to the variable,
        // so a trait method is found even where `i32::abs` exists.
        let default_choice = self.dot_selection(
            site,
            default.ty().into(),
            name,
            (false, None),
            InherentCandidates::Exclude,
            None,
        );
        let origin = |choice: &Result<Option<(MethodSelection, SelectedReceiver)>>| match choice {
            Ok(Some((MethodSelection::Trait(method), receiver))) => {
                Some((method.origin(), receiver.borrow))
            }
            _ => None,
        };
        let mut common = origin(&default_choice);
        let mut first =
            (!matches!(default_choice, Ok(None))).then_some((default.ty(), default_choice));
        let mut multiple = false;
        for candidate in Primitive::ALL {
            if candidate == default
                || !matches!(
                    (default, candidate),
                    (Primitive::Integer(_), Primitive::Integer(_))
                        | (Primitive::Float(_), Primitive::Float(_))
                )
            {
                continue;
            }
            let choice = self.dot_selection(
                site,
                candidate.ty().into(),
                name,
                (false, None),
                InherentCandidates::Exclude,
                None,
            );
            if matches!(choice, Ok(None)) {
                continue;
            }
            let origin = origin(&choice);
            if first.is_some() {
                multiple = true;
                if common != origin {
                    common = None;
                }
            } else {
                common = origin;
                first = Some((candidate.ty(), choice));
            }
        }
        if multiple && let Some(((declaration, definition, autoref), borrow)) = common {
            return Ok(Some((
                MethodSelection::Trait(LexicalSelection::Inferred {
                    declaration,
                    definition,
                    subject: actual,
                    autoref,
                }),
                SelectedReceiver {
                    base: actual,
                    dereferences: 0,
                    borrow,
                    unsize: false,
                    borrow_term: None,
                    argument_borrows: None,
                    lifetimes: ReceiverLifetimes::Ordinary,
                    inspection: ReceiverInspection::Immediate,
                },
            )));
        }
        if multiple {
            return Err(self
                .checker
                .error(site, "multiple applicable methods for this receiver"));
        }
        let (ty, choice) = first.unwrap_or((default.ty(), Ok(None)));
        if choice.as_ref().is_ok_and(Option::is_some) {
            self.unify(actual, ty.into(), site)?;
        }
        choice
    }

    fn inherent_receiver_key(
        &mut self,
        site: Site,
        name: crate::names::NameId,
        shape: Option<Shape<Term>>,
    ) -> Result<Option<(DefId, crate::names::NameId)>> {
        let Some(nominal) = shape.and_then(|shape| {
            declarations::receivers::inherent_head(
                self.checker.graph,
                &self.checker.typed.types,
                shape,
            )
        }) else {
            return Ok(None);
        };
        self.checker.demand_inherent_member(site, nominal, name)?;
        let key = (nominal, name);
        if self.const_query {
            self.checker.require_early_methods(site, key)?;
        }
        Ok(self
            .checker
            .inherent
            .names
            .contains_key(&key)
            .then_some(key))
    }

    fn dot_selection(
        &mut self,
        site: Site,
        actual: Term,
        name: crate::names::NameId,
        (retain_lookup_types, constructor): (bool, Option<Term>),
        inherent: InherentCandidates,
        misses: Option<&mut ProbeMisses>,
    ) -> Result<Option<(MethodSelection, SelectedReceiver)>> {
        let mut layers = [ReceiverLayer::Shared; 129];
        let mut referents = [actual; 129];
        let (target, count) =
            self.lookup_reference_layers(site, actual, &mut layers, &mut referents)?;
        let (root, target_shape) = self.shape(target);
        if let (Some(Shape::Projection(member, ..)), Some(ty)) = (target_shape, root.concrete()) {
            self.prepare_local_result_contract(site, ty, member)?;
        }
        let end = self.extend_wrapped_receiver(site, count, &mut layers, &mut referents)?;
        let (key, pointer_method, slice_method) = match inherent {
            InherentCandidates::Include => (
                self.inherent_receiver_key(site, name, target_shape)?,
                self.pointer_method(name, target_shape),
                self.slice_inherent(name),
            ),
            InherentCandidates::Exclude => (None, None, None),
        };
        let mut lexical = None;
        let mut unavailable = None;
        let mut lookups = ReceiverLookups::default();
        let array = matches!(
            target_shape,
            Some(Shape::Array(..) | Shape::DependentArray(..))
        );
        let defer_lookups = retain_lookup_types
            && key.is_some()
            && matches!(target_shape, Some(Shape::Aggregate(_, _, regions, arguments))
                if regions != List::EMPTY && arguments != List::EMPTY);
        for dereferences in 0..=count {
            let mut base = referents[dereferences];
            for mut borrow in [None, Some(false), Some(true)] {
                let start = if let Some(mutable) = borrow {
                    if retain_lookup_types && !mutable {
                        base = self
                            .known_method_subject(site, base)?
                            .map_or(base, Term::from);
                    }
                    layers[dereferences] = ReceiverLayer::reference(mutable);
                    dereferences
                } else {
                    dereferences + 1
                };
                let candidate_layers = &layers[start..=count];
                let mut selected = if let Some(method) = pointer_method
                    && candidate_layers.is_empty()
                {
                    MethodSelection::BuiltinInherent(target, method)
                } else if let Some((method, mutable)) = slice_method
                    && matches!(target_shape, Some(Shape::Slice(_)))
                    && candidate_layers == [ReceiverLayer::reference(mutable)]
                {
                    MethodSelection::BuiltinInherent(target, method)
                } else if let Some(key) = key
                    && let (Some(method), _) = self.pick_inherent(
                        site,
                        Some(target),
                        key,
                        (Some(candidate_layers), false),
                        &mut unavailable,
                    )?
                {
                    MethodSelection::Inherent {
                        method,
                        subject: target,
                        lookups: if borrow.is_none() {
                            std::mem::take(&mut lookups)
                        } else {
                            ReceiverLookups::default()
                        },
                    }
                } else if end != count
                    && inherent == InherentCandidates::Include
                    && let Some((method, subject)) = self.pick_wrapped_inherent(
                        site,
                        name,
                        &layers[start..=end],
                        &referents[start..=end],
                        count + 1 - start,
                        &mut unavailable,
                    )?
                {
                    MethodSelection::Inherent {
                        method,
                        subject,
                        lookups: if borrow.is_none() {
                            std::mem::take(&mut lookups)
                        } else {
                            ReceiverLookups::default()
                        },
                    }
                } else if let Some(choice) = self.bound_dot(
                    site,
                    name,
                    &layers[start..=end],
                    &referents[dereferences..=end],
                    borrow.is_some(),
                    &mut unavailable,
                )? {
                    MethodSelection::Bound(choice)
                } else {
                    let candidates = if let Some(candidates) = lexical {
                        candidates
                    } else {
                        let candidates = self.checker.trait_visibility.candidates(
                            self.checker.graph,
                            &self.checker.typed.traits,
                            site,
                            name,
                        )?;
                        lexical = Some(candidates);
                        candidates
                    };
                    let shapes = &referents[dereferences..=end];
                    let Some(choice) = self.dot_trait(
                        site,
                        name,
                        candidates,
                        (&layers[start..=end], shapes, borrow.is_some()),
                        &mut unavailable,
                    )?
                    else {
                        if retain_lookup_types && let Some(mutable) = borrow {
                            if defer_lookups {
                                // Both autoref candidates have failed when
                                // the mutable candidate fails.
                                if mutable {
                                    lookups.push(base);
                                }
                            } else if mutable {
                                self.retain_receiver_shape(base, false);
                                if !(array && dereferences == count) {
                                    self.retain_receiver_shape(base, true);
                                }
                            }
                        }
                        continue;
                    };
                    if let Some(constructor) = constructor {
                        // The receiver expression provides the selected
                        // lexical method's Self before the autoref lookup.
                        self.known_method_subject(site, constructor)?;
                    }
                    MethodSelection::Trait(choice)
                };
                if defer_lookups {
                    std::mem::take(&mut lookups).retain(self);
                    if borrow == Some(true) {
                        self.retain_receiver_shape(base, false);
                    }
                }
                let dereferenced = (dereferences < count
                    && layers[dereferences + 1] == ReceiverLayer::Mutable)
                    .then(|| referents[dereferences + 1]);
                let (lifetimes, inspection) = self.prepare_receiver_lookup(
                    &selected,
                    base,
                    borrow,
                    dereferenced,
                    (retain_lookup_types, defer_lookups, constructor.is_some()),
                )?;
                let mut place_depth = dereferences;
                // Keep a place reborrow when receiver lookup selected an
                // inferred reference-valued Self. Other shared thin
                // receivers can pass their existing pointer.
                if borrow.is_none()
                    && dereferences < count
                    && (layers[dereferences + 1] == ReceiverLayer::Mutable
                        || matches!(selected, MethodSelection::Trait(LexicalSelection::Inferred {
                            declaration, subject, ..
                        }) if subject == referents[dereferences]
                            && self.method_receiver_shape(declaration).is_some_and(|(_, depth)| depth == 0))
                        || self.checker.listing.semantics
                            && matches!(selected, MethodSelection::Bound(_))
                        || matches!(target_shape, Some(Shape::Object(..)))
                        || matches!(selected, MethodSelection::BuiltinInherent(..))
                        || self.checker.listing.types
                            && matches!(selected, MethodSelection::Inherent { method, .. }
                                if self.checker.graph.atomic_op(method).is_some())
                        || self.wide_receiver_reborrow(&selected, referents[dereferences + 1]))
                {
                    place_depth += 1;
                    borrow = Some(layers[place_depth] == ReceiverLayer::Mutable);
                    if let MethodSelection::Trait(LexicalSelection::Inferred {
                        subject,
                        autoref,
                        ..
                    }) = &mut selected
                        && *subject == referents[dereferences]
                    {
                        // A reference-valued Self uses the region of the
                        // place reborrow.
                        *subject = referents[place_depth];
                        *autoref = borrow;
                    }
                }
                return Ok(Some((
                    selected,
                    SelectedReceiver {
                        base: referents[place_depth],
                        dereferences: u8::try_from(place_depth)?,
                        borrow,
                        unsize: false,
                        borrow_term: None,
                        argument_borrows: None,
                        lifetimes,
                        inspection,
                    },
                )));
            }
        }
        let slice = self.select_slice_receiver(
            site,
            name,
            target,
            lexical,
            u8::try_from(count)?,
            (retain_lookup_types, slice_method, &mut unavailable),
        )?;
        if slice.is_some() {
            return Ok(slice);
        }
        if let Some(misses) = misses {
            if let Some(method) = unavailable {
                misses.unavailable.get_or_insert(method);
            }
            misses.inherent_mismatch |= key.is_some();
            return Ok(None);
        }
        if let Some(method) = unavailable {
            self.check_method_availability(site, method)?;
        }
        if key.is_some() {
            return Err(self
                .checker
                .error(site, "no applicable inherent method for this receiver"));
        }
        Ok(None)
    }

    fn lookup_reference_layers(
        &mut self,
        site: Site,
        actual: Term,
        layers: &mut [ReceiverLayer; 129],
        referents: &mut [Term; 129],
    ) -> Result<(Term, usize)> {
        let mut target = actual;
        let mut count = 0;
        // The top-level receiver already had a chance to settle before
        // numeric method lookup. A dereferenced receiver may need its own.
        let mut advanced = self.shape(actual).1.is_none();
        loop {
            match self.shape(target).1 {
                Some(Shape::Reference(mutable, _, referent)) => {
                    if count == 128 {
                        return Err(self
                            .checker
                            .error(site, "method candidate work budget exhausted"));
                    }
                    count += 1;
                    layers[count] = ReceiverLayer::reference(mutable);
                    referents[count] = referent;
                    target = referent;
                }
                None if !advanced && self.checker.has_trait_predicates() => {
                    self.advance_callable_traits()?;
                    advanced = true;
                }
                _ => break,
            }
        }
        Ok((target, count))
    }

    fn prepare_receiver_lookup(
        &mut self,
        selected: &MethodSelection,
        base: Term,
        borrow: Option<bool>,
        dereferenced: Option<Term>,
        (retain, defer, constructor): (bool, bool, bool),
    ) -> FactResult<(ReceiverLifetimes, ReceiverInspection)> {
        let inspection = match (selected, borrow) {
            (MethodSelection::Bound(choice), None) if self.inspects_opaque_body_call(choice) => {
                ReceiverInspection::OpaqueBodyCall
            }
            (MethodSelection::Bound(choice), Some(_))
                if self.checker.inspect_generics && dereferenced.is_none() =>
            {
                if choice.has_quantified_lifetimes() {
                    ReceiverInspection::QuantifiedBound
                } else if let Some(slots) = choice.quantified_argument_slots(self.checker) {
                    ReceiverInspection::QuantifiedTypeArguments(slots)
                } else if let Some(slots) = choice.quantified_receiver_slots()
                    && base
                        .concrete()
                        .is_some_and(|base| self.opaque_family_receiver(base, choice.declaration))
                {
                    ReceiverInspection::QuantifiedFamily(slots)
                } else if self
                    .checker
                    .borrowed_associated_output(choice.declaration)
                    .is_some()
                {
                    if self.has_pending_opaque_producer(base) {
                        ReceiverInspection::OpaqueProducer
                    } else {
                        ReceiverInspection::AssociatedOutput
                    }
                } else if borrow == Some(false)
                    && base
                        .concrete()
                        .is_some_and(|base| self.deferred_opaque_lookup(base, choice.declaration))
                {
                    ReceiverInspection::OpaqueLookup
                } else {
                    ReceiverInspection::Immediate
                }
            }
            (
                MethodSelection::Inherent {
                    method, subject, ..
                },
                Some(_),
            ) if retain => {
                let owner = self.checker.inherent.methods[method];
                if self.has_callable_receiver(owner, *subject) {
                    ReceiverInspection::InherentConditions
                } else if self.method_returns_borrowed_opaque(*method) {
                    ReceiverInspection::OpaqueCapture
                } else if self.checker.inspect_generics
                    && constructor
                    && self.region_free_generic_receiver(base)
                {
                    ReceiverInspection::InherentConstructor
                } else {
                    ReceiverInspection::InherentBorrow
                }
            }
            (MethodSelection::Trait(choice), Some(true))
                if retain
                    && !defer
                    && self.returns_exclusive_receiver_borrow(choice.origin().0)? =>
            {
                ReceiverInspection::ExclusiveResult
            }
            (MethodSelection::Trait(LexicalSelection::Exact(choice)), Some(false))
                if self.checker.inspect_generics
                    && self.checker.closed_trait(choice.goal)
                    && self
                        .checker
                        .borrowed_family_method(choice.declaration)
                        .is_some() =>
            {
                ReceiverInspection::BorrowedFamily
            }
            (MethodSelection::Trait(LexicalSelection::Exact(choice)), Some(false))
                if retain
                    && dereferenced.is_none()
                    && self.checker.inspect_generics
                    && self.has_trait_opaque_result(choice.declaration)
                    && self
                        .checker
                        .typed
                        .traits
                        .dispatched_method(choice.implementation, choice.declaration)?
                        == choice.declaration =>
            {
                self.default_opaque_receiver_result(choice.goal, choice.declaration)
                    .map_or_else(
                        || {
                            if self
                                .checker
                                .borrowed_associated_output(choice.declaration)
                                .is_some()
                            {
                                ReceiverInspection::AssociatedOutput
                            } else {
                                ReceiverInspection::Immediate
                            }
                        },
                        ReceiverInspection::OpaqueDefault,
                    )
            }
            (MethodSelection::Trait(choice), Some(_))
                if self.checker.inspect_generics
                    && self
                        .checker
                        .borrowed_associated_output(choice.origin().0)
                        .is_some() =>
            {
                ReceiverInspection::AssociatedOutput
            }
            _ => ReceiverInspection::Immediate,
        };
        let lifetimes =
            self.selected_receiver_lifetimes(retain, selected, base, borrow, dereferenced)?;
        if self.checker.inspect_generics
            && retain
            && matches!(selected, MethodSelection::Bound(_))
            && let Some(base) = base.concrete()
        {
            self.retain_opaque_receiver_static_view(base);
        }
        if retain
            && !defer
            && !matches!(
                inspection,
                ReceiverInspection::ExclusiveResult
                    | ReceiverInspection::InherentConstructor
                    | ReceiverInspection::InherentConditions
                    | ReceiverInspection::OpaqueCapture
                    | ReceiverInspection::QuantifiedFamily(_)
            )
            && borrow == Some(true)
        {
            self.retain_receiver_shape(base, false);
        }
        if retain
            && matches!(
                inspection,
                ReceiverInspection::Immediate | ReceiverInspection::AssociatedOutput
            )
            && lifetimes != ReceiverLifetimes::ReferenceSelf
            && let Some(mutable) = borrow
        {
            self.retain_receiver_shape(base, mutable);
        }
        Ok((lifetimes, inspection))
    }

    pub(super) fn retain_receiver_shape(&mut self, base: Term, mutable: bool) {
        if let Some(base) = base.concrete() {
            // The lookup type carries only the reference shape. The real
            // receiver borrow is assigned its own region when forming the call.
            self.checker
                .typed
                .types
                .intern(Shape::Reference(mutable, Region::Static, base));
        }
    }

    fn wide_receiver_reborrow(&mut self, selection: &MethodSelection, referent: Term) -> bool {
        let method = match selection {
            MethodSelection::Trait(selection) => selection.origin().0,
            MethodSelection::Inherent { method, .. } => *method,
            _ => return false,
        };
        matches!(
            self.shape(referent).1,
            Some(Shape::Slice(_) | Shape::Primitive(Primitive::Str))
        ) && self
            .method_receiver_shape(method)
            .is_some_and(|(_, depth)| depth != 0)
    }

    fn dot_trait(
        &mut self,
        site: Site,
        name: crate::names::NameId,
        candidates: List,
        (layers, referents, autoref): (&[ReceiverLayer], &[Term], bool),
        unavailable: &mut Option<DefId>,
    ) -> Result<Option<LexicalSelection>> {
        let mut selected = None;
        let count = self.checker.trait_visibility.get(candidates).len();
        for index in 0..count {
            let definition = self.checker.trait_visibility.get(candidates)[index];
            let Some(&declaration) = self
                .checker
                .typed
                .traits
                .method_names
                .get(&(definition, name))
            else {
                continue;
            };
            if !autoref && self.skip_legacy_iterator_receiver(site, declaration, referents[0])? {
                continue;
            }
            let Some((_, depth)) = self.method_receiver_shape(declaration) else {
                continue;
            };
            let depth = depth as usize;
            if depth > layers.len() {
                continue;
            }
            if !self.receiver_layers(site, declaration, &layers[..depth])? {
                continue;
            }
            let candidate = if depth == 0 && autoref {
                self.spend_method_candidate(site)?;
                self.probe_lexical(
                    site,
                    definition,
                    declaration,
                    referents[0],
                    Some(layers[0] == ReceiverLayer::Mutable),
                )?
            } else {
                let subject = referents[depth - usize::from(autoref)];
                self.lexical_implementation(site, subject, definition, declaration)?
            };
            let Some(candidate) = candidate else { continue };
            if self.library_method_unavailable(declaration, site) {
                unavailable.get_or_insert(declaration);
                continue;
            }
            if selected.replace(candidate).is_some() {
                return Err(self
                    .checker
                    .error(site, "multiple applicable methods for this receiver"));
            }
        }
        Ok(selected)
    }

    /// Whether `method` belongs to a library feature this crate has not
    /// enabled. As rustc's probe does, a method lookup passes over such a
    /// method while a stable one applies at any step, and reports the
    /// feature only when nothing else applies.
    pub(in crate::names::types::body) fn library_method_unavailable(
        &self,
        method: DefId,
        site: Site,
    ) -> bool {
        self.checker
            .graph
            .unavailable_library_feature(method, site, None)
            .is_some()
    }

    fn skip_legacy_iterator_receiver(
        &mut self,
        site: Site,
        method: DefId,
        receiver: Term,
    ) -> Result<bool> {
        use crate::edition::Edition;
        let graph = self.checker.graph;
        let into_iter = graph
            .role(crate::names::source_bindings::Role::IntoIterIntoIter)
            .or_else(|| {
                graph
                    .iteration
                    .as_deref()
                    .map(|(header, _)| header.into_iterator.method)
            });
        if into_iter != Some(method) {
            return Ok(false);
        }
        let offset = match self.checker.syntax(site) {
            Syntax::MethodCall(_, name, _) => name.start,
            Syntax::GenericMethodCall(_, name, _) => self.checker.span(site.child(name)).start,
            _ => return Ok(false),
        };
        let edition = graph.edition_at(site.file, offset);
        if edition >= Edition::E2024 {
            return Ok(false);
        }
        if matches!(
            self.shape(receiver).1,
            Some(Shape::Array(..) | Shape::DependentArray(..))
        ) {
            return Ok(edition < Edition::E2021);
        }
        Ok(self
            .box_payload(site, receiver)?
            .is_some_and(|payload| matches!(self.shape(payload).1, Some(Shape::Slice(_)))))
    }

    pub(super) fn retain_exclusive_receiver_lookups(&mut self) -> Result<()> {
        for index in 0..self.scratch.method_calls.len() {
            let call = &self.scratch.method_calls[index];
            if call.deferred_exclusive_lookup {
                let (source, actual) = (call.source, call.actual);
                let Some(Shape::Reference(true, _, base)) = self.shape(actual).1 else {
                    unreachable!();
                };
                let Some(base) = self.known_method_subject(source, base)? else {
                    continue;
                };
                // The returned reference and its local binding establish
                // their types before the receiver search's shape probes.
                self.retain_receiver_shape(base.into(), false);
                self.retain_receiver_shape(base.into(), true);
            }
        }
        Ok(())
    }

    pub(super) fn finish_method_calls(&mut self) -> Result<()> {
        self.finish_unused_opaque_receiver_borrows()?;
        for index in 0..self.scratch.method_calls.len() {
            let PendingMethodCall {
                source,
                callable,
                receiver,
                actual,
                borrowed,
                coercion,
                dereferences,
                ..
            } = self.scratch.method_calls[index];
            let facts = MethodCall {
                callable: self.finish_term(callable)?,
                receiver: self.finish_term(receiver)?,
                borrow: borrowed.then(|| self.finish_term(actual)).transpose()?,
                dereferences: u32::from(dereferences),
            };
            self.checker.typed.associated.calls.insert(source, facts);
            if self.checker.listing.semantics
                && !borrowed
                && let Shape::Item(method, ..) = self.checker.typed.types.get(facts.callable)
                && self.checker.inherent.methods.contains_key(&method)
                && let Some(actual) = self.known_method_subject(source, actual)?
                && matches!(self.checker.typed.types.get(actual),
                    Shape::Aggregate(_, _, regions, arguments)
                    if regions != List::EMPTY && arguments != List::EMPTY)
            {
                self.checker.retain_receiver_field_schema(source, actual)?;
            }
            if self.checker.listing.semantics
                && let Some(kind) = coercion
            {
                let actual = match facts.borrow {
                    Some(borrow) => borrow,
                    None => self.finish_term(actual)?,
                };
                self.checker.typed.regions.push(RegionFact::Coercion {
                    body: self.regions.root,
                    source,
                    actual,
                    expected: facts.receiver,
                    kind,
                });
            }
            if self.checker.requests.bodies
                && matches!(coercion, Some(RegionCoercion::ArrayToSlice))
            {
                let types = &mut self.checker.typed.types;
                let Shape::Reference(mutable, region, _) =
                    types.get(facts.borrow.ok_or(Missing("borrow information"))?)
                else {
                    unreachable!()
                };
                let Shape::Reference(_, _, referent) = types.get(facts.receiver) else {
                    unreachable!()
                };
                let wide_borrow = types.intern(Shape::Reference(mutable, region, referent));
                self.checker
                    .typed
                    .associated
                    .wide_receiver_borrows
                    .insert(source, wide_borrow);
            }
        }
        Ok(())
    }

    fn spend_method_candidate(&mut self, source: Site) -> Result<()> {
        if self.checker.inherent.work == 1_000_000 {
            return Err(self
                .checker
                .error(source, "method candidate work budget exhausted"));
        }
        self.checker.inherent.work += 1;
        Ok(())
    }

    pub(super) fn method_name(&self, mut site: Site) -> Option<crate::names::NameId> {
        let graph = self.checker.graph;
        loop {
            match self.checker.syntax(site) {
                Syntax::Applied(name, ..) | Syntax::Qualified(_, _, name) => {
                    site = site.child(name);
                }
                Syntax::Path(_, segments) => {
                    site = self.checker.children(site, segments).next_back()?;
                }
                Syntax::MethodName(span) => return self.dot_method_name(site.file, span),
                Syntax::Name => return Some(graph.modules.file(site.file).name(site.node)),
                _ => return None,
            }
        }
    }

    pub(super) fn dot_method_name(&self, file: FileId, span: Span) -> Option<crate::names::NameId> {
        let graph = self.checker.graph;
        let spelling = graph.modules.file(file).source.spelling(span);
        graph.names.find(spelling).or_else(|| {
            let mut scratch = String::new();
            let name = crate::interner::normalize(spelling, &mut scratch);
            (name != spelling).then(|| graph.names.find(name)).flatten()
        })
    }

    pub(super) fn record_path_binding(&mut self, site: Site, def: DefId) {
        if self.checker.requests.bodies {
            self.checker
                .typed
                .links
                .push((site, NodeLink::Binding(def)));
        }
    }

    pub(super) fn check_method_access(&mut self, site: Site, method: DefId) -> Result<()> {
        if self
            .checker
            .graph
            .allows(self.checker.graph.def(method).access, self.module)
        {
            self.check_method_availability(site, method)
        } else {
            Err(self
                .checker
                .error(site, "semantic type or associated item is private"))
        }
    }

    fn check_method_availability(&mut self, site: Site, method: DefId) -> Result<()> {
        if let Some((at, message)) = self
            .checker
            .graph
            .unavailable_library_item(method, site, None)
        {
            return Err(self.checker.error_at(site, at, message));
        }
        if let Some(attributes) = &mut self.checker.attributes {
            attributes.deprecated_associated_item(self.checker.graph, site, method)?;
        }
        Ok(())
    }
}
