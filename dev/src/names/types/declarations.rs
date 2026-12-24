use crate::fasthash::HashMap;
use crate::names::types::FactResult;
use crate::source::output_index;
use std::sync::Arc;

use crate::literal::{
    Literal,
    number::{FloatType, IntType},
};
use crate::syntax::TypeFlavor;
use crate::syntax::items::{FunctionQualifiers, GenericKind, Item, ItemKind};

use super::aggregates::AggregateDeclarations;
use super::regions::Predicate;
use super::store::{Abi, List, NEVER, Primitive, Shape, TypeId, UNIT};
use super::terms::{Class, Term, Terms};
use super::{
    BinaryOp, Checker, Children, ClosureId, DefId, Error, ExpansionError, FileId, Function, Graph,
    Initializer, InitializerKind, MethodCall, Missing, Namespace, NodeId, NonZeroU32, Parameter,
    Region, RegionFact, RegionOrigin, RegionUnit, Result, Site, Syntax, Target, TypedCrate, Types,
    UnaryOp, constants, declarations, equality, instances, layout, regions, site_key, store,
    table_slot, terms,
};

mod assignments;
mod destruction;
mod field_reflection;
mod function;
pub(super) mod generics;
mod initializers;
mod intrinsic;
mod memory;
mod transmute;
pub(super) use transmute::TransmuteUses;
mod atomic;
mod normalization;
pub(super) mod opaque;
mod quantified;
pub(super) use opaque::OpaqueReturns;
pub(super) mod receivers;
pub(super) mod trait_visibility;
pub(super) mod traits;
pub(super) use generics::Generics;
use generics::{reject_unselected_arguments, segment_arguments};

type FunctionInput = (Site, Site, InputType);

pub(super) const WIDE_FLOAT: &str =
    "wide floating type requires its feature or actual literal macro allowance";

pub(super) type ClosureNames = Arc<HashMap<DefId, u32>>;

#[derive(Clone, Default)]
pub(super) struct Binder {
    names: HashMap<DefId, BoundLifetime>,
    enclosing_closure_names: Option<ClosureNames>,
    next: u32,
    mode: LifetimeMode,
    candidate: Option<Region>,
    ambiguous: bool,
}

#[derive(Clone, Default)]
struct BoundLifetime {
    index: Option<u32>,
    input: bool,
    output: bool,
    predicate: bool,
}

#[derive(Clone, Copy, Default)]
enum LifetimeMode {
    #[default]
    Local,
    Input,
    ClosureContextInput,
    ClosureOutput,
    ImplHeader,
    Output,
    Alias,
    Predicate,
    /// An associated constant's type when its owner has no lifetime in scope:
    /// an elided lifetime is `'static`, as in a free constant.
    Static,
}

impl Binder {
    pub(super) fn static_elision() -> Self {
        Self {
            mode: LifetimeMode::Static,
            ..Self::default()
        }
    }

    pub(super) fn closure_inputs(
        names: Option<ClosureNames>,
        imported: u32,
        contextual: bool,
    ) -> Self {
        Self {
            enclosing_closure_names: names,
            next: imported,
            mode: if contextual {
                LifetimeMode::ClosureContextInput
            } else {
                LifetimeMode::Input
            },
            ..Self::default()
        }
    }

    pub(super) fn closure_names(&self) -> Option<ClosureNames> {
        if self.names.is_empty() {
            self.enclosing_closure_names.clone()
        } else {
            Some(Arc::new(
                self.names
                    .iter()
                    .filter_map(|(&def, lifetime)| lifetime.index.map(|index| (def, index)))
                    .collect(),
            ))
        }
    }

    pub(super) fn closure_output(&mut self, contextual: bool) {
        self.mode = if contextual && self.candidate.is_some() && !self.ambiguous {
            LifetimeMode::Output
        } else {
            LifetimeMode::ClosureOutput
        };
    }

    pub(super) fn relate_closure_input_regions(&mut self, pairs: &[(Region, Region)]) {
        if let Some(candidate @ Region::Pending(_)) = self.candidate
            && let Some((_, expected)) = pairs.iter().find(|&&(written, _)| written == candidate)
        {
            self.candidate = Some(*expected);
        }
    }

    pub(super) fn closure_locals(&mut self) -> u32 {
        self.mode = LifetimeMode::Local;
        self.next
    }

    fn observe(&mut self, region: Region) {
        self.candidate = match self.candidate {
            None => Some(region),
            Some(candidate) if candidate == region => Some(region),
            _ => {
                self.ambiguous = true;
                self.candidate
            }
        };
    }

    fn allocate(&mut self) -> u32 {
        let index = self.next;
        self.next += 1;
        index
    }
}

#[derive(Default)]
struct ProjectionContext {
    receiver: bool,
    impl_header: bool,
    generic_default: bool,
}

#[derive(Default)]
struct ElisionContext {
    static_lifetime: bool,
    reject_const_captures: bool,
}

pub(super) struct Annotation<'a, 'g> {
    checker: &'a mut Checker<'g>,
    terms: &'a mut Terms,
    facts: &'a mut Vec<(Site, Term)>,
    scoped_facts: Option<&'a mut Vec<(usize, u32)>>,
    frames: Vec<Binder>,
    quantifier_frame: usize,
    local: bool,
    regions: Option<&'a mut RegionUnit>,
    elision: ElisionContext,
    predicates: Vec<(Site, Predicate)>,
    substitutions: regions::substitute::Substituter,
    erased_binders: u32,
    written_lifetimes: u32,
    bound_lifetime_uses: u32,
    signature_source: Option<Site>,
    signature_component: Option<Site>,
    callable_frame: Option<NonZeroU32>,
    signature_predicates_ready: bool,
    compound_signature_equations: Option<Box<traits::SignatureEquations>>,
    opaque_result_frame: Option<usize>,
    concrete_capture_scope: Option<Box<traits::projections::ConcreteCaptureScope>>,
    scoped_self: Option<(DefId, TypeId)>,
    projections: ProjectionContext,
    signature_receivers: Option<Box<traits::projections::SignatureReceivers>>,
    projection_owner: Option<DefId>,
    projection_site: Option<Site>,
    projection_parent: Option<DefId>,
    projection_equality: Option<(traits::Application, Option<Shape<TypeId>>)>,
    projection_requirement: ProjectionRequirement<Site>,
    projection_assumptions: Option<&'a traits::Assumptions>,
    shorthand: Option<Box<traits::projections::Shorthand>>,
    self_projection_traits: Option<Box<crate::fasthash::HashSet<DefId>>>,
    local_projections: Option<&'a mut traits::projections::BodyProjections>,
    alias_regions: Option<regions::BodyAliases<'a>>,
    projection_alias: Option<DefId>,
}

#[derive(Clone, Copy, Default)]
enum ProjectionRequirement<S> {
    #[default]
    Written,
    Callable(u32),
    CallableInput,
    Bound(S),
    ContainingType(S),
}

pub(super) const CONST_CAPTURE: &str =
    "constant expression cannot use an enclosing generic parameter";

pub(super) enum BodyAnnotation {
    Type(Site),
    LocalType(Site),
    Shorthand {
        prefix: Site,
        member: Site,
        parameter: DefId,
    },
    Qualified {
        subject: Site,
        path: Site,
        member: Site,
    },
}

impl Checker<'_> {
    pub(super) fn declarations(
        &mut self,
        constructors: &mut Vec<(DefId, TypeId, u32)>,
    ) -> Result<destruction::DropImpls> {
        let drop_impls = destruction::DropImpls::collect(self)?;
        let mut associated = receivers::Associated::collect(self)?;
        self.flow.regions |= !drop_impls.is_empty();
        if let Some(base) = self.graph.primitive_base {
            for (offset, primitive) in Primitive::ALL.into_iter().enumerate() {
                self.typed.definitions[base.index() + offset] = Some(primitive.ty());
            }
        }
        self.reserve_foreign_types()?;
        if self.flow.regions {
            self.reserve_call_trait_types()?;
            self.reserve_generic_parameters(&drop_impls, &associated)?;
            self.reserve_lifetime_arities()?;
        }
        self.reserve_memory_declarations()?;
        let mut aggregates = AggregateDeclarations::reserve(self)?;
        if self.for_lowir {
            self.reserve_operators()?;
        }
        self.reserve_library_option()?;
        if self.graph.atomic.is_none() || !self.for_lowir {
            self.reserve_library_result()?;
        }
        if self.for_lowir
            && self
                .graph
                .comparison
                .as_ref()
                .is_some_and(|comparison| comparison.explicit)
        {
            self.reserve_comparison()?;
        }
        if self.flow.regions {
            AggregateDeclarations::declare_range(self)?;
            AggregateDeclarations::declare_manually_drop(self)?;
            AggregateDeclarations::declare_slice_cursors(self)?;
            self.reserve_iteration()?;
            if self.for_lowir {
                self.reserve_clone_hook()?;
            }
        }
        if associated.is_empty() && !self.listing.semantics {
            for slot in 0..self.generics.parameters.len() {
                self.reserve_rigid_parameter(slot)?;
            }
        }
        let mut terms = Terms::default();
        let mut facts = Vec::new();
        let mut dependencies = Vec::new();
        let mut syntax = Vec::new();
        let const_formation = self.flow.regions
            && (self.generics.has_const_parameters() || self.graph.type_level_const_queries);
        let aggregates = if const_formation {
            let associated_constants = self.for_lowir || self.inspect_traits;
            self.reserve_initializers(|scope| {
                drop_impls.owns(scope) || associated.owns(scope) && !associated_constants
            });
            aggregates.defer_fields();
            *constructors = aggregates.complete_all(self, &mut terms, &mut facts)?;
            self.record_private_nominals();
            None
        } else {
            Some(aggregates)
        };
        let mut drop_signatures =
            associated.prepare(self, &drop_impls, (&mut terms, &mut facts), const_formation)?;
        for (index, &def) in self.graph.definitions.locals() {
            use super::super::Kind;
            if !matches!(
                def.kind,
                Kind::Alias
                    | Kind::Function
                    | Kind::Const
                    | Kind::Static
                    | Kind::Struct
                    | Kind::Enum
            ) {
                continue;
            }
            let id = DefId::new(index);
            let destructor = drop_impls.owns(def.scope);
            if destructor && !self.listing.semantics {
                continue;
            }
            let nominal = matches!(def.kind, Kind::Struct | Kind::Enum);
            if !nominal && self.typed.definitions[index].is_some() {
                continue;
            }
            let Some(source) = def.site else { continue };
            let Syntax::Item(item, _) = self.syntax(source) else {
                continue;
            };
            let item =
                self.graph.modules.file(source.file).arena.items.records[item.0 as usize].clone();
            dependencies.clear();
            match item.kind {
                ItemKind::TypeAlias(_, Some(_)) => dependencies.push(id),
                ItemKind::Struct(..) | ItemKind::Enum(..) => {
                    if !self.flow.regions && self.children(source, item.generics).len() != 0 {
                        return Err(
                            self.error(source, "generic aggregates require a later assignment")
                        );
                    }
                    for (owner, fields) in
                        AggregateDeclarations::field_lists(self.graph, source, &item.kind)
                    {
                        for field in self
                            .children(owner, fields)
                            .filter_map(|site| self.graph.unwrapped(site))
                        {
                            let (_, _, annotation) =
                                self.syntax(field).field().ok_or(Missing("field syntax"))?;
                            self.alias_dependencies(
                                field.child(annotation),
                                &mut syntax,
                                &mut dependencies,
                            );
                        }
                    }
                }
                ItemKind::Function { .. } => {
                    self.function_alias_dependencies(source, &item, &mut syntax, &mut dependencies);
                }
                ItemKind::Const(ty, _) | ItemKind::Static { ty, .. } => {
                    self.alias_dependencies(source.child(ty), &mut syntax, &mut dependencies);
                }
                _ => continue,
            }
            for &dependency in &dependencies {
                self.complete_alias(dependency, &mut terms, &mut facts)?;
            }
            if !matches!(item.kind, ItemKind::Function { .. }) {
                self.complete_parameter_declarations(id)?;
            }
            match item.kind {
                ItemKind::Function { .. } if destructor => {
                    let signature = drop_signatures
                        .remove(&id)
                        .ok_or(Missing("drop signatures entry"))?;
                    self.declare_function(
                        id,
                        source,
                        &item,
                        (&mut terms, &mut facts),
                        Some(signature),
                    )?;
                }
                ItemKind::Function { .. } if associated.owns(def.scope) => {
                    associated.function(self, id, source, &item, (&mut terms, &mut facts))?;
                }
                ItemKind::Function { body, .. }
                    if body.is_some()
                        || self.graph.source_intrinsic(id).is_some()
                        || self.graph.intrinsic_headers.binary_search(&id).is_ok()
                        || self
                            .graph
                            .role(crate::names::source_bindings::Role::SliceLen)
                            == Some(id)
                        || self
                            .library
                            .is_some_and(|lib| lib.imports.contains_key(&id)) =>
                {
                    self.declare_function(id, source, &item, (&mut terms, &mut facts), None)?;
                }
                ItemKind::Const(ty, value) => {
                    if let Some(owner) = self.typed.traits.constant_owner(id) {
                        self.associated_constant_type(
                            id,
                            source,
                            (ty, value),
                            owner,
                            (&mut terms, &mut facts),
                        )?;
                    } else {
                        self.initializer(
                            id,
                            source,
                            ty,
                            value,
                            InitializerKind::Const,
                            (&mut terms, &mut facts),
                        )?;
                    }
                }
                ItemKind::Static {
                    ty,
                    value,
                    mutable,
                    unsafe_,
                    safe,
                } => {
                    if self.for_lowir && value.is_some() && (unsafe_ || safe) {
                        return Err(self.graph.project_type_diagnostic(
                            source.file,
                            self.span(source).end,
                            "static safety qualifier requires a foreign declaration",
                        ));
                    }
                    self.initializer(
                        id,
                        source,
                        ty,
                        value,
                        if mutable {
                            InitializerKind::StaticMut
                        } else {
                            InitializerKind::Static
                        },
                        (&mut terms, &mut facts),
                    )?;
                }
                _ => {}
            }
        }
        drop(drop_signatures);
        if let Some(aggregates) = aggregates {
            *constructors = aggregates.complete_all(self, &mut terms, &mut facts)?;
        }
        self.complete_deferred_fields(&mut terms, &mut facts)?;
        self.restore_function_declaration_order();
        associated.finish(self)?;
        self.validate_defaults()?;
        self.validate_alias_predicates()?;
        Ok(drop_impls)
    }

    pub(super) fn require_const_function(&mut self, def: DefId, site: Site) -> Result<()> {
        let definition = self.graph.def(def);
        if self.typed.definitions[def.index()].is_some() {
            return Ok(());
        }
        if self
            .graph
            .scope(definition.scope)
            .flags
            .has(crate::names::ScopeFlags::ASSOCIATED)
        {
            return self.require_early_method(site, def);
        }
        let Some(source) = definition.site else {
            return Ok(());
        };
        if !matches!(self.syntax(source), Syntax::Item(..)) {
            return Ok(());
        }
        let item = self.item(source).clone();
        if !matches!(item.kind, ItemKind::Function { body: Some(_), .. })
            && !self
                .library
                .is_some_and(|lib| lib.imports.contains_key(&def))
        {
            return Ok(());
        }
        self.start_const_query(site, source, constants::QueryKind::FunctionSignature)?;
        let mut terms = Terms::default();
        let mut facts = Vec::new();
        let mut dependencies = Vec::new();
        self.function_alias_dependencies(source, &item, &mut Vec::new(), &mut dependencies);
        for dependency in dependencies {
            self.complete_alias(dependency, &mut terms, &mut facts)?;
        }
        self.declare_function(def, source, &item, (&mut terms, &mut facts), None)?;
        self.note_early_function_declaration();
        self.finish_const_query(source);
        Ok(())
    }

    fn function_alias_dependencies(
        &self,
        source: Site,
        item: &Item,
        syntax: &mut Vec<Site>,
        dependencies: &mut Vec<DefId>,
    ) {
        let ItemKind::Function {
            parameters, result, ..
        } = item.kind
        else {
            unreachable!();
        };
        for param in self
            .children(source, parameters)
            .filter_map(|site| self.graph.unwrapped(site))
        {
            if let Syntax::Parameter(_, Some(ty)) = self.syntax(param) {
                self.alias_dependencies(param.child(ty), syntax, dependencies);
            }
        }
        if self.flow.regions {
            for predicate in self.children(source, item.where_clause) {
                if let Syntax::Where(_, subject, _) = self.syntax(predicate)
                    && !is_lifetime(self, predicate.child(subject))
                {
                    self.alias_dependencies(predicate.child(subject), syntax, dependencies);
                }
            }
        }
        if let Some(result) = result {
            self.alias_dependencies(source.child(result), syntax, dependencies);
        }
    }

    fn declaration_abi(
        &self,
        id: DefId,
        source: Site,
        qualifiers: &FunctionQualifiers,
        definition: bool,
    ) -> (Abi, Option<bool>) {
        if let Some(import) = self.library.and_then(|library| library.imports.get(&id)) {
            return (import.abi, Some(import.unsafe_));
        }
        let native = qualifiers.external()
            && (self.for_lowir
                || definition
                    && (self.library.is_some()
                        || self.inspect_traits
                        || self.constants.inspect
                        || self.graph.source_provider()));
        let abi = match super::linkage::callable_convention(self.graph, source, qualifiers.abi()) {
            Some(abi @ (Abi::RustCall | Abi::Unadjusted | Abi::Custom))
                if qualifiers.external() =>
            {
                abi
            }
            Some(abi) if (abi.uses_sysv() || abi.uses_win64()) && native => abi,
            _ => Abi::Rust,
        };
        (abi, None)
    }

    fn declare_function(
        &mut self,
        id: DefId,
        source: Site,
        item: &Item,
        (terms, facts): (&mut Terms, &mut Vec<(Site, Term)>),
        mut method: Option<receivers::Method>,
    ) -> Result<Option<TypeId>> {
        let ItemKind::Function {
            ref qualifiers,
            parameters,
            result,
            body,
        } = item.kind
        else {
            unreachable!()
        };
        if self.for_lowir {
            self.check_foreign_declaration(id, source, item, qualifiers)?;
        }
        if self.parameterized(id) && self.graph.main_binding() == Some(id) && self.for_lowir {
            return Err(self.error(source, "main cannot have type or const parameters"));
        }
        let scoped_self = method
            .as_mut()
            .and_then(|method| self.refine_method_self_size(source, item, method));
        let required_trait = body.is_none() && method.is_some();
        let after_receiver = self.listing.semantics
            && method
                .as_ref()
                .and_then(|method| method.input)
                .is_some_and(|(_, _, input)| matches!(input, InputType::Receiver { .. }));
        if !after_receiver {
            self.complete_parameter_declarations(id)?;
        }
        let (abi, external_unsafe) =
            self.declaration_abi(id, source, qualifiers, method.is_none() && body.is_some());
        self.check_callable_abi(source, qualifiers.abi(), abi)?;
        self.check_naked_declaration(id, source, item, abi, method.is_some())?;
        self.check_caller_tracking(id, source, qualifiers, abi)?;
        let (async_signature, async_drop) =
            self.async_declaration_form(id, source, qualifiers, abi, body.is_some())?;
        let receiver = method.as_ref().and_then(|method| method.input);
        let (input, variadic) = self.function_inputs(source, parameters, receiver)?;
        if variadic {
            self.check_variadic_signature(source, abi, body.is_some())?;
        }
        let sig = Signature {
            source,
            generics: item.generics,
            parameters: input.iter().map(|&(_, _, ty)| ty).collect(),
            result: result.map(|node| source.child(node)),
            unsafe_: external_unsafe.unwrap_or(qualifiers.is_unsafe())
                || self.typed.target_features(id).implicit_safety(),
            abi,
            variadic,
            asynchronous: async_signature,
            kind: SignatureKind::Item,
            receiver_parameters: after_receiver.then_some(id),
            declaration: Some(id),
        };
        let mut scoped_facts = Vec::new();
        let inspect_traits = self.inspect_traits;
        let mut lower = Annotation::new(self, terms, facts, None, None);
        lower.scoped_self = scoped_self;
        lower.scoped_facts = inspect_traits.then_some(&mut scoped_facts);
        lower.projection_parent = method.as_ref().map(|method| method.owner);
        let impl_binder = method.as_ref().map(|method| method.binder.clone());
        let captures = method
            .as_ref()
            .filter(|method| !method.destructor)
            .map_or(0, |method| method.binder.next);
        let (signature, binder) = lower.signature_parts(sig, 0, item.where_clause, impl_binder)?;
        let (written, original) = lower.declaration_signature(&signature)?;
        let mut predicates = std::mem::take(&mut lower.predicates);
        let receiver_inputs = lower.signature_receivers.take();
        drop(lower);
        let self_ty = receiver.and(method.as_ref()).map(|m| m.target);
        let slice_len = self
            .graph
            .role(crate::names::source_bindings::Role::SliceLen);
        if slice_len == Some(id)
            && !(qualifiers.constant
                && body.is_some()
                && self_ty.is_some_and(|ty| {
                    receivers::valid_slice_length_signature(&self.typed.types, ty, written)
                }))
        {
            return Err(self.error(
                source,
                "slice length language item requires a const inherent slice method",
            ));
        }
        let mut projected_self = self_ty.filter(|&ty| self.typed.types.contains_projection(ty));
        let is_destructor = method.as_ref().is_some_and(|method| method.destructor);
        if let Some(method) = method {
            if is_destructor {
                let signature = self.typed.types.intern(written);
                method.validate_drop(self, source, signature, &binder)?;
            }
            predicates.extend(method.predicates);
        }
        if !predicates.is_empty()
            && let Some(results) = &mut self.typed.traits.results
        {
            let self_parameter = self
                .typed
                .traits
                .method_traits
                .get(&id)
                .filter(|_| self.graph.has_source_sysroot())
                .map(|&(_, subject)| subject);
            results.record_method_inputs(
                id,
                &self.typed.types,
                self_parameter,
                &self.typed.definitions,
                &predicates,
            );
        }
        if inspect_traits {
            self.record_callable_result_input(id, written)?;
        }
        self.register_signature_contract(
            id,
            &binder,
            (captures, is_destructor),
            original.unwrap_or(written),
            predicates,
        )?;
        if inspect_traits
            && !is_destructor
            && binder.next != 0
            && let Some(body) = body
        {
            self.retain_signature_family_regions(id, source.child(body), binder.next)?;
        }
        let normalized = self.normalize_signature_equations(
            id,
            source,
            written,
            facts,
            &scoped_facts,
            projected_self.as_mut(),
        )?;
        let normalized = self.inspect_conditional_signature(id, source, normalized, facts)?;
        if inspect_traits {
            self.retain_header_receiver_signature(id, normalized)?;
        }
        if self.inspect_generics && body.is_some() {
            self.retain_family_body_result(normalized, original)?;
        }
        let signature = self.typed.types.intern(normalized);
        if async_drop {
            self.check_async_drop_signature(id, signature)
                .map_err(|message| self.error(source, message))?;
        }
        self.check_panic_handler(id, source, signature, qualifiers)?;
        if self.graph.intrinsic_headers.binary_search(&id).is_ok() {
            self.validate_intrinsic_header(id, source, signature)?;
        } else if let Some(operation) = self.graph.source_intrinsic(id) {
            self.validate_source_intrinsic(
                id,
                source,
                signature,
                operation,
                (qualifiers.constant, body.is_some()),
            )?;
            self.typed.body_features.direct_source_call |=
                operation.direct() && !operation.has_parameters();
        }
        if self.inspect_generics {
            self.retain_static_family_signature(id, signature)?;
            self.retain_unconstrained_family_inputs(id, signature)?;
        }
        let original =
            original.or_else(|| (self.inspect_traits && written != normalized).then_some(written));
        let original = original.map(|shape| self.typed.types.intern(shape));
        if written != normalized
            && let Some(original) = original
        {
            self.record_folded_signature(id, original)?;
        }
        self.register_projected_body(id, signature, body.is_some())?;
        if let Some(receivers) = receiver_inputs {
            self.record_conditional_receiver_inputs(id, receivers.projections())?;
        }
        let Shape::Function {
            parameters,
            binders,
            ..
        } = self.typed.types.get(signature)
        else {
            unreachable!()
        };
        if abi == Abi::RustCall
            && super::linkage::rust_call_inputs(&self.typed.types, parameters)
                .is_none_or(|(prefix, _)| prefix.len() != usize::from(receiver.is_some()))
            && !self.valid_source_rust_call(source, id, parameters, receiver.is_some())?
        {
            return Err(self.error(
                source,
                "functions with the rust-call ABI must take a single non-self tuple argument",
            ));
        }
        if body.is_some() && binder.next != binders {
            self.typed.contracts.body_universals.insert(id, binder.next);
        }
        let well_formed = self.typed.types.well_formed(signature);
        let sized = required_trait || self.declaration_signature_storage(id, signature);
        let defer_storage = self.for_lowir
            && body.is_some()
            && !required_trait
            && !self.status.aggregate_properties_ready
            && self.typed.types.has_generic_aggregates();
        if (!well_formed || !sized) && !defer_storage {
            let contextual = (self.typed.types.contains_projection(signature)
                || self.typed.types.has_parameters(signature)
                    && self.typed.traits.method_traits.contains_key(&id))
            .then(|| self.trait_signature_sized(id, source, signature, !required_trait))
            .transpose()?
            .unwrap_or(false);
            if !contextual {
                let message = if well_formed {
                    "function parameters and result must be sized"
                } else {
                    "function signature contains an ill-formed type"
                };
                return Err(self.error(source, message));
            }
        }
        self.publish_function_declaration(
            (id, source, signature, original),
            (body, binder, async_drop),
            (input, parameters, required_trait),
            facts,
            is_destructor,
        )?;
        Ok(projected_self)
    }

    pub(super) fn permits_unsized_parameters(&self, signature: TypeId) -> bool {
        if !self.graph.requests_feature("unsized_fn_params") {
            return false;
        }
        let types = &self.typed.types;
        matches!(types.get(signature), Shape::Function { abi: Abi::Rust | Abi::RustCall, parameters, result, .. }
            if types.sized(result) && !types.lists.get(parameters).iter().any(|&ty| types.foreign_tail(ty)))
    }

    pub(super) fn declaration_signature_storage(&self, def: DefId, signature: TypeId) -> bool {
        self.typed.types.function_io_sized(signature)
            || self.typed.signature_assumes_sized(def, signature)
            || self.permits_unsized_parameters(signature)
    }

    fn function_inputs(
        &mut self,
        source: Site,
        parameters: Children,
        receiver: Option<(Site, Site, InputType)>,
    ) -> Result<(Vec<FunctionInput>, bool)> {
        let mut inputs: Vec<_> = receiver.into_iter().collect();
        let explicit = self
            .children(source, parameters)
            .filter_map(|site| self.graph.unwrapped(site))
            .skip(inputs.len());
        for site in explicit {
            if self.variadic_parameter(site) {
                return Ok((inputs, true));
            }
            let Syntax::Parameter(pattern, Some(ty)) = self.syntax(site) else {
                return Err(self.error(site, "unsupported function parameter"));
            };
            inputs.push((
                site,
                site.child(pattern),
                InputType::Annotation(site.child(ty)),
            ));
        }
        for &(_, pattern, _) in inputs.iter().rev() {
            if self.is_anonymous_trait_parameter(pattern) {
                self.lint_anonymous_parameter(pattern, self.span(pattern).start)?;
            }
        }
        Ok((inputs, false))
    }

    fn is_anonymous_trait_parameter(&self, pattern: Site) -> bool {
        let span = self.span(pattern);
        span.start == span.end && matches!(self.syntax(pattern), Syntax::Wildcard)
    }

    fn register_projected_body(
        &mut self,
        id: DefId,
        signature: TypeId,
        has_body: bool,
    ) -> FactResult<()> {
        if !self.typed.types.contains_projection(signature) {
            return Ok(());
        }
        self.record_projected_signature(id, signature)?;
        if !self.for_lowir || !has_body {
            return Ok(());
        }
        // A lifetime-only where clause can select a result just as a
        // type argument can. Check the generic body now and specialize
        // the native signature under the demanded caller's proof.
        if self.graph.def(id).kind == super::super::Kind::Function
            && let Some(contract) = self.typed.contracts.signatures.get(&id)
            && !contract.early.is_empty()
            && contract.predicates.iter().any(|&(_, bound)| {
                matches!(bound, Predicate::Trait(goal) if goal.has_regions(&self.typed.types))
            })
        {
            self.typed.templates.entry(id)
                .or_insert_with(|| instances::Template::new(std::iter::empty()));
        }
        Ok(())
    }

    fn register_signature_contract(
        &mut self,
        id: DefId,
        binder: &Binder,
        (captures, is_destructor): (u32, bool),
        written: Shape<TypeId>,
        predicates: Vec<(Site, Predicate)>,
    ) -> Result<()> {
        if self.flow.regions
            && (is_destructor
                || captures != 0
                || !binder.names.is_empty()
                || !predicates.is_empty())
        {
            let constrained = self.signature_constraining_inputs(written, binder);
            let mut early = Vec::new();
            for (&def, lifetime) in &binder.names {
                let index = lifetime.index.ok_or(Missing("signature lifetime index"))?;
                if index >= captures
                    && (lifetime.predicate
                        || lifetime.output
                            && !constrained
                                .as_ref()
                                .map_or(lifetime.input, |inputs| inputs[index as usize]))
                {
                    early.push((
                        def,
                        regions::EarlyParameter {
                            index,
                            input: lifetime.input,
                            output: lifetime.output,
                        },
                    ));
                }
            }
            early.sort_unstable_by_key(|&(def, _)| def);
            self.typed.contracts.signatures.insert(
                id,
                regions::Signature {
                    predicates,
                    early: (0..captures)
                        .map(|index| regions::EarlyParameter {
                            index,
                            input: false,
                            output: false,
                        })
                        .chain(early.into_iter().map(|(_, parameter)| parameter))
                        .collect(),
                },
            );
        }
        Ok(())
    }

    fn signature_constraining_inputs(
        &self,
        written: Shape<TypeId>,
        binder: &Binder,
    ) -> Option<Vec<bool>> {
        let Shape::Function { parameters, .. } = written else {
            unreachable!()
        };
        let types = &self.typed.types;
        let inputs = types.lists.get(parameters);
        if !binder
            .names
            .values()
            .any(|lifetime| lifetime.input && lifetime.output && !lifetime.predicate)
            || !inputs
                .iter()
                .any(|&ty| types.has_regions(ty) && types.contains_projection(ty))
        {
            return None;
        }
        // A projection can erase a lifetime in its inputs. Only a
        // constraining occurrence elsewhere can make that slot late-bound.
        let mut constrained = vec![false; binder.next as usize];
        let mut walk = regions::types::Walk::constraining();
        for &input in inputs {
            for &region in &walk.summary(&self.typed, input).free {
                if let Region::Bound { depth: 0, index } = region {
                    constrained[index as usize] = true;
                }
            }
        }
        (!walk.exhausted).then_some(constrained)
    }

    pub(super) fn retain_captured_signature(&mut self, def: DefId, signature: TypeId) {
        let Some(contract) = self.typed.contracts.signatures.get(&def) else {
            return;
        };
        if contract.early.is_empty() {
            return;
        }
        let types = &self.typed.types;
        let Shape::Function {
            binders, result, ..
        } = types.get(signature)
        else {
            unreachable!()
        };
        let reverse = self.inspect_generics
            && matches!(types.get(result), Shape::Tuple(fields)
            if self.typed.opaque_returns.as_ref().is_some_and(|returns| returns.contains_owner(def))
                || self.typed.traits.method_traits.contains_key(&def)
                    && types.lists.get(fields).iter().any(|&ty| self.borrowed_family_projection(ty)));
        let mut arguments = vec![None; binders as usize];
        for (index, param) in (0_u32..).zip(&contract.early) {
            arguments[param.index as usize] = Some(Region::Bound { depth: 1, index });
        }
        let mut late = 0;
        let arguments: Vec<_> = arguments
            .into_iter()
            .map(|region| {
                region.unwrap_or_else(|| {
                    let index = late;
                    late += 1;
                    Region::Bound { depth: 0, index }
                })
            })
            .collect();
        let mut substitute = regions::substitute::Substituter::default();
        let mut retain = |substitute: &mut regions::substitute::Substituter| {
            substitute.signature(
                &mut self.typed.types,
                signature,
                late,
                &regions::substitute::Substitution {
                    arguments: &arguments,
                    captures: &[],
                    remove_binder: false,
                },
            )
        };
        if reverse {
            substitute.with_reversed_tuples(retain);
        } else {
            retain(&mut substitute);
        }
    }

    fn alias_dependencies(&self, root: Site, work: &mut Vec<Site>, aliases: &mut Vec<DefId>) {
        work.push(root);
        while let Some(site) = work.pop() {
            match self.syntax(site) {
                Syntax::Name | Syntax::Path(..) => {
                    if let Syntax::Path(_, segments) = self.syntax(site) {
                        for segment in self.children(site, segments).rev() {
                            if let Syntax::Applied(_, arguments, _, _) = self.syntax(segment) {
                                work.extend(self.children(segment, arguments).rev());
                            }
                        }
                    }
                    if let Some(&def) = self.references.get(&site)
                        && self.graph.def(def).kind == super::super::Kind::Alias
                        && self.typed.definitions[def.index()].is_none()
                        && !self.typed.traits.results.as_ref().is_some_and(|results| {
                            results.trait_at(self.graph.def(def).scope).is_some()
                        })
                    {
                        aliases.push(def);
                    }
                }
                Syntax::Type(flavor, list) => match flavor {
                    TypeFlavor::Array => work.extend(self.children(site, list).take(1)),
                    TypeFlavor::Ref | TypeFlavor::RefMut => {
                        work.extend(self.children(site, list).next_back());
                    }
                    _ => work.extend(self.children(site, list).rev()),
                },
                Syntax::Group(node)
                | Syntax::Attributed(_, _, node)
                | Syntax::Expansion(_, Some(node)) => work.push(site.child(node)),
                Syntax::FunctionType(id) => {
                    let signature = &self
                        .graph
                        .modules
                        .file(site.file)
                        .arena
                        .items
                        .function_types[id as usize];
                    work.extend(signature.result.map(|node| site.child(node)));
                    work.extend(
                        self.children(site, signature.parameters)
                            .rev()
                            .filter_map(|param| self.graph.unwrapped(param))
                            .filter_map(|param| {
                                self.syntax(param).field().map(|(_, _, ty)| param.child(ty))
                            }),
                    );
                }
                _ => {}
            }
        }
    }

    fn reserve_lifetime_arities(&mut self) -> Result<()> {
        for (index, def) in self.graph.definitions.locals() {
            use super::super::Kind;
            if !matches!(def.kind, Kind::Alias | Kind::Struct | Kind::Enum) {
                continue;
            }
            let Some(site) = def.site else {
                continue;
            };
            let Syntax::Item(item, _) = self.syntax(site) else {
                continue;
            };
            let item = &self.graph.modules.file(site.file).arena.items.records[item.0 as usize];
            let binder = self.nominal_binder(site, item.generics)?;
            if binder.next != 0 {
                self.typed
                    .contracts
                    .arities
                    .insert(DefId::new(index), binder.next);
            }
        }
        Ok(())
    }

    fn nominal_binder(&self, site: Site, generics: Children) -> Result<Binder> {
        let mut binder = Binder {
            mode: LifetimeMode::Output,
            ..Binder::default()
        };
        for generic in self
            .children(site, generics)
            .filter_map(|site| self.graph.unwrapped(site))
        {
            let Syntax::Generic(id) = self.syntax(generic) else {
                unreachable!()
            };
            let parameter =
                &self.graph.modules.file(generic.file).arena.items.generics[id as usize];
            if !matches!(parameter.kind, GenericKind::Lifetime) {
                continue;
            }
            if matches!(self.syntax(site), Syntax::Bound(..) | Syntax::Where(..)) {
                self.check_quantified_lifetime(generic, parameter.bounds)?;
            }
            let index = binder.allocate();
            binder.names.insert(
                *self
                    .bindings
                    .get(&generic)
                    .ok_or(Missing("nominal lifetime binding"))?,
                BoundLifetime {
                    index: Some(index),
                    ..BoundLifetime::default()
                },
            );
        }
        Ok(binder)
    }

    pub(super) fn nominal_annotation(
        &mut self,
        terms: &mut Terms,
        facts: &mut Vec<(Site, Term)>,
        def: DefId,
        site: Site,
    ) -> Result<TypeId> {
        self.lower_nominal_annotation(terms, facts, def, site, false)
    }

    fn lower_nominal_annotation(
        &mut self,
        terms: &mut Terms,
        facts: &mut Vec<(Site, Term)>,
        def: DefId,
        site: Site,
        generic_default: bool,
    ) -> Result<TypeId> {
        if !self.flow.regions {
            return self.item_annotation(terms, facts, site);
        }
        let owner = self.graph.def(def).source_site()?;
        let Syntax::Item(item, _) = self.syntax(owner) else {
            unreachable!()
        };
        let declaration = &self.graph.modules.file(owner.file).arena.items.records[item.0 as usize];
        let alias_result = matches!(declaration.kind, ItemKind::TypeAlias(_, Some(value))
            if owner.child(value) == site);
        let mut binder = self.nominal_binder(owner, declaration.generics)?;
        // A declared lifetime opens an output binder even though there is no
        // input from which to infer the result. A bare alias has no binder.
        if alias_result && binder.next == 0 {
            binder.mode = LifetimeMode::Alias;
        }
        let mut lower = Annotation::new(self, terms, facts, None, None);
        lower.frames.push(binder);
        lower.projection_owner = Some(def);
        lower.projections.generic_default = generic_default;
        if alias_result
            && lower
                .checker
                .graph
                .requests_feature("type_alias_impl_trait")
        {
            lower.opaque_result_frame = Some(lower.frames.len());
        }
        // A type alias incurs its projection obligations when used, even
        // when it has no parameters or supplies a closed default.
        if alias_result
            || generic_default && lower.checker.graph.def(def).kind == super::super::Kind::Alias
        {
            lower.projection_alias = Some(def);
        }
        let ty = lower.lower(site, 0)?.resolved_type()?;
        let written_lifetimes = lower.written_lifetimes != 0;
        if lower.erased_binders != 0 {
            self.record_erased_binder(site);
        }
        if written_lifetimes && (generic_default || alias_result) {
            self.generics.record_lifetime_type(site);
        }
        self.publish_type_facts(facts)?;
        Ok(ty)
    }

    fn record_erased_binder(&mut self, site: Site) {
        self.erased_binder_sites
            .get_or_insert_with(Box::default)
            .insert(site);
    }

    pub(super) fn has_erased_binder(&self, site: Site) -> bool {
        self.erased_binder_sites
            .as_ref()
            .is_some_and(|sites| sites.contains(&site))
    }

    pub(super) fn nominal_predicates(
        &mut self,
        owner: DefId,
        source: Site,
        item: &Item,
    ) -> Result<Vec<(Site, Predicate)>> {
        let binder = self.nominal_binder(source, item.generics)?;
        self.predicates_with_binder(owner, source, item, binder, Vec::new())
    }

    fn predicates_with_binder(
        &mut self,
        owner: DefId,
        source: Site,
        item: &Item,
        mut binder: Binder,
        predicates: Vec<(Site, Predicate)>,
    ) -> Result<Vec<(Site, Predicate)>> {
        binder.mode = LifetimeMode::Predicate;
        let mut terms = Terms::default();
        let mut facts = Vec::new();
        let mut lower = Annotation::new(self, &mut terms, &mut facts, None, None);
        lower.frames.push(binder);
        lower.projection_owner = Some(owner);
        lower.predicates = predicates;
        let parameters = lower.lower_predicates(source, item.generics, item.where_clause)?;
        if lower.checker.inspect_traits
            && !parameters.is_empty()
            && lower.checker.typed.traits.supertraits.contains_key(&owner)
        {
            lower
                .checker
                .typed
                .traits
                .trait_parameter_bounds
                .get_or_insert_with(Box::default)
                .insert(owner, parameters);
        }
        Ok(lower.predicates)
    }

    pub(super) fn item_annotation(
        &mut self,
        terms: &mut Terms,
        facts: &mut Vec<(Site, Term)>,
        site: Site,
    ) -> Result<TypeId> {
        let term = Annotation::new(self, terms, facts, None, None).lower(site, 0)?;
        self.publish_type_facts(facts)?;
        Ok(term.resolved_type()?)
    }

    fn publish_type_facts(&mut self, facts: &mut Vec<(Site, Term)>) -> FactResult<()> {
        for (site, term) in facts.drain(..) {
            self.record(site, term.resolved_type()?, None);
        }
        Ok(())
    }

    fn declare_pattern(&mut self, mut site: Site, ty: TypeId) -> Result<(Site, Option<DefId>)> {
        if !self.direct_pattern(site) {
            return Ok((site, None));
        }
        loop {
            match self.syntax(site) {
                Syntax::Group(inner)
                | Syntax::Attributed(_, _, inner)
                | Syntax::Expansion(_, Some(inner)) => {
                    self.record(site, ty, None);
                    site = site.child(inner);
                }
                Syntax::Binding {
                    by_ref: false,
                    subpattern: None,
                    ..
                }
                | Syntax::Receiver(..)
                | Syntax::Name => {
                    let def = self
                        .bindings
                        .get(&site)
                        .copied()
                        .ok_or_else(|| self.error(site, "unsupported parameter pattern"))?;
                    self.typed.definitions[def.index()] = Some(ty);
                    self.record(site, ty, Some(def));
                    return Ok((site, Some(def)));
                }
                Syntax::Wildcard => {
                    self.record(site, ty, None);
                    return Ok((site, None));
                }
                _ => return Ok((site, None)),
            }
        }
    }

    pub(super) fn body_annotation(
        &mut self,
        terms: &mut Terms,
        facts: &mut Vec<(Site, Term)>,
        regions: &mut RegionUnit,
        binder: &mut Option<Binder>,
        (source, reject_const_captures, scoped_self): (
            BodyAnnotation,
            bool,
            Option<(DefId, TypeId)>,
        ),
        (projections, assumptions, aliases): (
            &mut traits::projections::BodyProjections,
            Option<&traits::Assumptions>,
            Option<regions::BodyAliases<'_>>,
        ),
    ) -> Result<Term> {
        let mut annotation = Annotation::new(self, terms, facts, Some(regions), binder.take())
            .with_const_capture_check(reject_const_captures)
            .with_local_projections(projections);
        annotation.projection_assumptions = assumptions;
        annotation.alias_regions = aliases;
        annotation.scoped_self = scoped_self;
        if annotation.checker.inspect_generics
            && let BodyAnnotation::LocalType(site) = source
        {
            annotation.projection_site = Some(site);
        }
        let term = match source {
            BodyAnnotation::Type(site) | BodyAnnotation::LocalType(site) => {
                annotation.lower(site, 0)?
            }
            BodyAnnotation::Shorthand {
                prefix,
                member,
                parameter,
            } => {
                let ty = annotation
                    .lower_shorthand_projection(member, prefix, member, parameter, 0)?
                    .ok_or_else(|| {
                        annotation
                            .checker
                            .error(prefix, "associated type prefix has no type")
                    })?;
                annotation.facts.push((member, ty));
                ty
            }
            BodyAnnotation::Qualified {
                subject,
                path,
                member,
            } => {
                let ty = annotation.qualified_projection(
                    member,
                    (subject.node, path.node, member.node),
                    0,
                )?;
                annotation.facts.push((member, ty));
                ty
            }
        };
        *binder = annotation.frames.pop();
        Ok(term)
    }

    fn wide_float_allowed(&self, site: Site, kind: FloatType, literal: bool) -> FactResult<bool> {
        let flag = match kind {
            FloatType::F16 => 1,
            FloatType::F128 => 2,
            _ => return Ok(true),
        };
        Ok(self.features.wide_float & flag != 0
            || (literal
                && self
                    .graph
                    .expansion
                    .as_ref()
                    .ok_or(Missing("expansion state"))?
                    .allows_wide_float_at(site.file, self.span(site).start, flag)))
    }

    fn valid_source_rust_call(
        &mut self,
        source: Site,
        method: DefId,
        parameters: List,
        receiver: bool,
    ) -> Result<bool> {
        use crate::names::source_bindings::Role;
        use traits::{Application, Assumptions};

        let Some(definition) = self.graph.role(Role::Tuple) else {
            return Ok(false);
        };
        let Some(&[subject]) = self
            .typed
            .types
            .lists
            .get(parameters)
            .get(usize::from(receiver)..)
        else {
            return Ok(false);
        };
        let goal = Application {
            definition,
            subject,
            lifetimes: List::EMPTY,
            arguments: List::EMPTY,
        };
        let trait_owner = self
            .typed
            .traits
            .method_traits
            .get(&method)
            .map(|&(owner, _)| owner);
        let owners = [Some(method), trait_owner].into_iter().flatten();
        if owners.clone().any(|owner| {
            self.owner_predicates(owner).iter().any(|&(_, predicate)| {
                matches!(predicate, Predicate::Trait(application) if application == goal)
            })
        }) {
            return Ok(true);
        }
        let mut assumptions = Assumptions::default();
        for owner in owners {
            assumptions.extend(self, owner, source)?;
        }
        Ok(assumptions.contains(goal))
    }

    pub(super) fn check_float_literal(&self, site: Site, kind: FloatType) -> Result<()> {
        if self.wide_float_allowed(site, kind, true)? {
            Ok(())
        } else {
            Err(self.error(site, WIDE_FLOAT))
        }
    }

    pub(super) fn check_primitive_constant_feature(&self, site: Site, ty: Primitive) -> Result<()> {
        if let Primitive::Float(kind) = ty
            && !self.wide_float_allowed(site, kind, false)?
        {
            return Err(self.error(site, WIDE_FLOAT));
        }
        Ok(())
    }

    pub(super) fn array_length(&self, mut site: Site) -> Result<u64> {
        loop {
            match self.syntax(site) {
                Syntax::Group(inner)
                | Syntax::Attributed(_, _, inner)
                | Syntax::Expansion(_, Some(inner)) => site = site.child(inner),
                Syntax::Literal(id) => {
                    return self.literal(site, id, |literal| match literal {
                        Literal::Integer(value)
                            if value.suffix.is_none_or(|kind| kind == IntType::Usize) =>
                        {
                            u64::try_from(value.magnitude()).map_err(|_| {
                                self.error(site, "integer literal is out of range for its type")
                            })
                        }
                        _ => Err(self.error(site, "array length must be usize")),
                    });
                }
                _ => {
                    return Err(self.error(site, "array length requires an integer literal"));
                }
            }
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum ArrayCount {
    Known(u64),
    Parameter(DefId),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SignatureKind {
    Item,
    Pointer,
    CallableObject,
}

struct Signature {
    source: Site,
    generics: Children,
    parameters: Vec<InputType>,
    result: Option<Site>,
    unsafe_: bool,
    abi: Abi,
    variadic: bool,
    asynchronous: bool,
    kind: SignatureKind,
    receiver_parameters: Option<DefId>,
    declaration: Option<DefId>,
}

struct SignatureParts {
    shape: Shape<Term>,
    inputs: Vec<Term>,
    sources: Vec<InputType>,
    output: Option<Site>,
}

#[derive(Clone, Copy)]
enum InputType {
    Annotation(Site),
    ValueReceiver(TypeId),
    ExplicitReceiver(Site, TypeId),
    Receiver {
        site: Site,
        named: bool,
        mutable: bool,
        target: TypeId,
        elide_output: bool,
    },
}

impl<'a, 'g> Annotation<'a, 'g> {
    fn inherit_type_lifetimes(&mut self, site: Option<Site>) {
        if site.is_some_and(|site| self.checker.has_erased_binder(site)) {
            self.erased_binders += 1;
        }
        if site.is_some_and(|site| self.checker.generics.has_lifetime_type(site)) {
            self.written_lifetimes += 1;
        }
    }

    pub(super) fn new(
        checker: &'a mut Checker<'g>,
        terms: &'a mut Terms,
        facts: &'a mut Vec<(Site, Term)>,
        regions: Option<&'a mut RegionUnit>,
        binder: Option<Binder>,
    ) -> Self {
        let frames = if regions.is_some() {
            vec![binder.unwrap_or_default()]
        } else {
            Vec::new()
        };
        Self {
            checker,
            terms,
            facts,
            scoped_facts: None,
            frames,
            quantifier_frame: 0,
            local: regions.is_some(),
            regions,
            elision: ElisionContext::default(),
            predicates: Vec::new(),
            substitutions: regions::substitute::Substituter::default(),
            erased_binders: 0,
            written_lifetimes: 0,
            bound_lifetime_uses: 0,
            signature_source: None,
            signature_component: None,
            callable_frame: None,
            signature_predicates_ready: false,
            compound_signature_equations: None,
            opaque_result_frame: None,
            concrete_capture_scope: None,
            scoped_self: None,
            projections: ProjectionContext::default(),
            signature_receivers: None,
            projection_owner: None,
            projection_site: None,
            projection_parent: None,
            projection_equality: None,
            projection_requirement: ProjectionRequirement::Written,
            projection_assumptions: None,
            shorthand: None,
            self_projection_traits: None,
            local_projections: None,
            alias_regions: None,
            projection_alias: None,
        }
    }

    pub(super) fn with_const_capture_check(mut self, reject: bool) -> Self {
        self.elision.reject_const_captures = reject;
        self
    }

    pub(super) fn with_local_projections(
        mut self,
        work: &'a mut traits::projections::BodyProjections,
    ) -> Self {
        self.local_projections = Some(work);
        self
    }

    pub(super) fn with_projection_regions(mut self, regions: &'a mut RegionUnit) -> Self {
        // Substitution already has the caller's input regions. It needs an
        // allocator for proof slots, without building an annotation binder.
        self.regions = Some(regions);
        self
    }

    pub(super) fn with_projection_assumptions(
        mut self,
        assumptions: &'a traits::Assumptions,
    ) -> Self {
        self.projection_assumptions = Some(assumptions);
        self
    }

    fn signature(
        &mut self,
        sig: Signature,
        depth: usize,
        where_clause: Children,
        outer: Option<Binder>,
    ) -> Result<(Term, Binder, Option<TypeId>)> {
        let (mut parts, binder) = self.signature_parts(sig, depth, where_clause, outer)?;
        if binder.names.is_empty() {
            self.normalize_captured_pointer_equations(&mut parts)?;
        }
        let signature = self.structure(parts.shape, &parts.inputs);
        let original = signature.concrete().and_then(|signature| {
            let shape = self.checker.typed.types.get(signature);
            self.original_signature(shape, &parts.sources, parts.output)
                .map(|shape| self.checker.typed.types.intern(shape))
        });
        Ok((signature, binder, original))
    }

    fn declaration_signature(
        &mut self,
        parts: &SignatureParts,
    ) -> Result<(Shape<TypeId>, Option<Shape<TypeId>>)> {
        let shape = parts.shape.try_map(Term::resolved_type, |_| {
            self.terms
                .concrete_list(&mut self.checker.typed.types, &parts.inputs)
        })?;
        let original = self.original_signature(shape, &parts.sources, parts.output);
        Ok((shape, original))
    }

    fn signature_parts(
        &mut self,
        sig: Signature,
        depth: usize,
        where_clause: Children,
        outer: Option<Binder>,
    ) -> Result<(SignatureParts, Binder)> {
        let Signature {
            source,
            generics,
            parameters,
            result,
            unsafe_,
            abi,
            variadic,
            asynchronous,
            kind,
            receiver_parameters,
            declaration,
        } = sig;
        let pointer = kind != SignatureKind::Item;
        if !pointer {
            self.signature_source = Some(source);
            self.projection_owner = declaration;
        }
        let associated = outer.is_some();
        let mut binder = outer.unwrap_or_default();
        for generic in self
            .checker
            .children(source, generics)
            .filter_map(|param| self.checker.graph.unwrapped(param))
        {
            let Syntax::Generic(id) = self.checker.syntax(generic) else {
                unreachable!()
            };
            let syntax = &self
                .checker
                .graph
                .modules
                .file(generic.file)
                .arena
                .items
                .generics[id as usize];
            if !matches!(syntax.kind, GenericKind::Lifetime)
                && self.checker.flow.regions
                && !pointer
            {
                continue;
            }
            if pointer && matches!(syntax.kind, GenericKind::Lifetime) {
                self.checker
                    .check_quantified_lifetime(generic, syntax.bounds)?;
            }
            if !matches!(syntax.kind, GenericKind::Lifetime)
                || (!self.checker.flow.regions
                    && self.checker.children(generic, syntax.bounds).len() != 0)
            {
                return Err(self
                    .checker
                    .error(generic, "unsupported signature generic parameter"));
            }
            if let Some(&def) = self.checker.bindings.get(&generic) {
                let declared_bound = self.checker.for_lowir
                    && self.checker.graph.syntax_features.trait_objects
                    && self.checker.children(generic, syntax.bounds).len() != 0;
                binder.names.insert(
                    def,
                    BoundLifetime {
                        predicate: declared_bound,
                        ..BoundLifetime::default()
                    },
                );
            }
        }
        if self.checker.for_lowir && self.checker.graph.syntax_features.trait_objects {
            for clause in self.checker.children(source, where_clause) {
                if let Syntax::Where(_, subject, _) = self.checker.syntax(clause)
                    && let Some(def) = self.checker.resolved_type(clause.child(subject))
                    && let Some(lifetime) = binder.names.get_mut(&def)
                {
                    lifetime.predicate = true;
                }
            }
        }
        self.frames.push(binder);
        let enclosing_callable = self.callable_frame;
        if pointer && self.callable_frame.is_none() {
            self.callable_frame = NonZeroU32::new(u32::try_from(self.frames.len())?);
        }
        let family_scope = pointer
            && self.checker.for_lowir
            && self.checker.has_associated_families()
            && self.local_projections.is_some();
        if family_scope {
            self.local_projections
                .as_mut()
                .ok_or(Missing("local projections"))?
                .begin_family_scope(u32::try_from(self.frames.len().saturating_sub(1))?)?;
        }
        let callable_inputs = self.callable_input_start(kind, source);
        let (inputs, result_lifetime) =
            self.lower_signature_inputs(&parameters, depth, pointer, receiver_parameters)?;
        self.defer_callable_inputs(kind, callable_inputs);
        let current = self.frames.last_mut().ok_or(Missing("active frame"))?;
        current.mode = LifetimeMode::Output;
        current.ambiguous = false;
        current.candidate = result_lifetime;
        let result_site = result;
        if !pointer && self.has_compound_result_equations(source, (generics, where_clause), result)
        {
            self.compound_signature_equations = Some(Box::default());
        }
        let saved_opaque_frame = self.opaque_result_frame;
        if !pointer {
            self.opaque_result_frame = Some(self.frames.len());
        }
        let mut result = match result_site {
            Some(site) => {
                if let Some(declaration) = declaration
                    && let Some(result) = self.associated_result(declaration, site)?
                {
                    result
                } else if self.checker.inspect_traits
                    && let (Some(owner), Some(method)) = (self.projection_parent, declaration)
                    && let Syntax::Type(TypeFlavor::Tuple, children) = self.checker.syntax(site)
                {
                    let result =
                        self.tuple_type(site, children, depth + 2, Some((owner, method, &inputs)))?;
                    self.push_type_fact(site, result)?
                } else {
                    self.lower(site, depth + 1)?
                }
            }
            None => UNIT.into(),
        };
        if asynchronous {
            result = self.lower_async_return(
                declaration.ok_or(Missing("member declaration"))?,
                source,
                result,
            )?;
        }
        if family_scope {
            self.local_projections
                .as_mut()
                .ok_or(Missing("local projections"))?
                .end_family_scope(inputs.iter().copied())?;
        }
        self.opaque_result_frame = saved_opaque_frame;
        self.callable_frame = enclosing_callable;
        if self.checker.flow.regions && !pointer && !self.signature_predicates_ready {
            self.lower_signature_predicates(source, generics, where_clause)?;
        }
        let mut binder = self.frames.pop().ok_or(Missing("active frame"))?;
        let callable_binders = binder.next;
        let quantified = self.checker.inspect_generics
            && self
                .predicates
                .iter()
                .any(|&(_, p)| matches!(p, Predicate::ForAll(_)));
        if pointer && callable_binders == 0 && !binder.names.is_empty() {
            // Keep the written binder for closed-bound classification. The
            // callable type itself is alpha-equivalent to one with no binder.
            self.erased_binders += 1;
        }
        if pointer
            && binder
                .names
                .values()
                .any(|lifetime| lifetime.output && !lifetime.input)
        {
            let message = if kind == SignatureKind::CallableObject {
                "call output lifetime is unconstrained by the trait inputs"
            } else {
                "function pointer output lifetime is unconstrained by its inputs"
            };
            return Err(self.checker.error(source, message));
        }
        if !pointer
            && binder
                .names
                .values()
                .any(|lifetime| lifetime.index.is_none())
        {
            // Preserve named function lifetimes for annotations in the body.
            let mut unused: Vec<_> = binder
                .names
                .iter_mut()
                .filter(|(_, lifetime)| lifetime.index.is_none())
                .collect();
            unused.sort_unstable_by_key(|(def, _)| **def);
            for (_, lifetime) in unused {
                lifetime.index = Some(binder.next);
                binder.next += 1;
            }
        }
        binder.mode = LifetimeMode::Local;
        let signature = SignatureParts {
            shape: Shape::Function {
                binders: if associated || quantified {
                    callable_binders
                } else {
                    binder.next
                },
                parameters: List::EMPTY,
                result,
                unsafe_,
                abi,
                variadic,
            },
            inputs,
            sources: parameters,
            output: result_site,
        };
        Ok((signature, binder))
    }

    fn lower_signature_inputs(
        &mut self,
        parameters: &[InputType],
        depth: usize,
        pointer: bool,
        mut receiver_parameters: Option<DefId>,
    ) -> Result<(Vec<Term>, Option<Region>)> {
        let mut inputs = Vec::with_capacity(parameters.len());
        let (mut candidate, mut count) = (None, 0);
        let mut receiver_lifetime = None;
        for &param in parameters {
            let current = self.frames.last_mut().ok_or(Missing("active frame"))?;
            current.mode = LifetimeMode::Input;
            current.candidate = None;
            current.ambiguous = false;
            let ty = match param {
                InputType::Annotation(site) if !pointer && self.checker.inspect_generics => {
                    let previous = self.signature_component.replace(site);
                    let ty = self.lower(site, depth + 1);
                    self.signature_component = previous;
                    ty?
                }
                InputType::Annotation(site) => self.lower(site, depth + 1)?,
                InputType::ValueReceiver(target) => target.into(),
                InputType::ExplicitReceiver(site, target) => {
                    let ty = self.lower(site, depth + 1)?;
                    match self
                        .checker
                        .receiver_output_region(ty.resolved_type()?, target)
                    {
                        Ok(region) => receiver_lifetime = region,
                        Err(()) => count += 2,
                    }
                    let frame = self.frames.last_mut().ok_or(Missing("active frame"))?;
                    frame.candidate = None;
                    frame.ambiguous = false;
                    ty
                }
                InputType::Receiver {
                    site,
                    named,
                    mutable,
                    target,
                    elide_output,
                } => {
                    let region = self.lifetime(site, named.then_some(site))?;
                    if elide_output {
                        receiver_lifetime = Some(region);
                    }
                    self.frames
                        .last_mut()
                        .ok_or(Missing("active frame"))?
                        .candidate = None;
                    self.structure(Shape::Reference(mutable, region, target.into()), &[])
                }
            };
            if let Some(owner) = receiver_parameters.take() {
                self.checker.complete_parameter_declarations(owner)?;
            }
            inputs.push(ty);
            let current = self.frames.last().ok_or(Missing("active frame"))?;
            if !current.ambiguous && current.candidate.is_some() {
                // Elision chooses one input parameter. Two parameters can
                // name the same lifetime without identifying a unique input.
                count += 1;
                candidate = current.candidate;
            } else if current.ambiguous {
                count += 2;
            }
        }
        Ok((
            inputs,
            receiver_lifetime.or(if count == 1 { candidate } else { None }),
        ))
    }

    fn lower_predicates(
        &mut self,
        source: Site,
        generics: Children,
        where_clause: Children,
    ) -> Result<std::ops::Range<usize>> {
        let annotations = self.facts.len();
        let first_parameter = self.predicates.len();
        let generics: Vec<_> = self
            .checker
            .children(source, generics)
            .filter_map(|site| self.checker.graph.unwrapped(site))
            .collect();
        for generic in generics {
            let Syntax::Generic(id) = self.checker.syntax(generic) else {
                unreachable!()
            };
            let syntax = &self
                .checker
                .graph
                .modules
                .file(generic.file)
                .arena
                .items
                .generics[id as usize];
            if self.checker.children(generic, syntax.bounds).len() == 0 {
                continue;
            }
            let subject = if matches!(syntax.kind, GenericKind::Lifetime) {
                let index = self.generic_index(generic)?;
                Predicate::Region(Region::Bound { depth: 0, index }, Region::Static)
            } else {
                let def = self.checker.bindings[&generic];
                Predicate::Type(self.checker.typed.definition_type(def)?, Region::Static)
            };
            self.lower_outlives(generic, syntax.bounds, subject, (false, false), None)?;
        }
        let parameters = first_parameter..self.predicates.len();
        let predicates: Vec<_> = self.checker.children(source, where_clause).collect();
        for site in predicates {
            let Syntax::Where(binders, subject, bounds) = self.checker.syntax(site) else {
                unreachable!()
            };
            if let Some(binders) = binders {
                if !self.advanced_bounds() {
                    return Err(self
                        .checker
                        .error(site, "unsupported higher-ranked where predicate"));
                }
                if let Some(nested) = self.checker.children(site, bounds).find(|&bound| {
                    matches!(self.checker.syntax(bound), Syntax::Bound(_, Some(_), _, _))
                }) {
                    return Err(self
                        .checker
                        .error(nested, "nested lifetime quantification is not allowed"));
                }
                self.with_quantifier(site, binders, |lower| {
                    lower.lower_where(site, subject, bounds)
                })?;
            } else {
                self.lower_where(site, subject, bounds)?;
            }
        }
        self.retain_predicate_annotations(annotations);
        Ok(parameters)
    }

    fn lower_where(&mut self, site: Site, subject: NodeId, bounds: Children) -> Result<()> {
        let subject = site.child(subject);
        let before = self.erased_binders;
        let parameters = self.bound_lifetime_uses;
        let lifetimes = self.written_lifetimes;
        let mut template = None;
        let predicate = if is_lifetime(self.checker, subject) {
            Predicate::Region(self.lifetime(subject, Some(subject))?, Region::Static)
        } else {
            let requirement = if self
                .projection_owner
                .is_some_and(|owner| self.checker.typed.traits.schemas.contains_key(&owner))
            {
                self.checker
                    .children(site, bounds)
                    .next()
                    .map_or(ProjectionRequirement::Written, ProjectionRequirement::Bound)
            } else {
                ProjectionRequirement::ContainingType(subject)
            };
            let outer = std::mem::replace(&mut self.projection_requirement, requirement);
            let start = self.facts.len();
            let ty = self.lower(subject, 0);
            self.projection_requirement = outer;
            let ty = ty?;
            self.retain_callable_predicate_subject(subject, ty);
            template = self.retain_trait_predicate_subject(subject, ty, start);
            Predicate::Type(ty.resolved_type()?, Region::Static)
        };
        // A projection can normalize to a closed type while its written
        // subject still depends on a lifetime parameter. Defer the bound
        // until use. Explicit 'static alone does not defer a closed bound.
        let written = (
            self.erased_binders != before || self.bound_lifetime_uses != parameters,
            self.written_lifetimes != lifetimes,
        );
        // An aliased Self still has to meet the bound at formation.
        // Only the written Self subject introduces an implied supertrait.
        let indirect_self = self
            .projection_owner
            .and_then(|owner| self.checker.typed.traits.schemas.get(&owner))
            .is_some_and(|schema| {
                let self_def = schema.self_def;
                matches!(predicate, Predicate::Type(ty, _)
                    if matches!(self.checker.typed.types.get(ty), Shape::Parameter(def, ..) if def == self_def))
                    && self.checker.resolved_type(subject) != Some(self_def)
            });
        let start = self.predicates.len();
        self.lower_outlives(site, bounds, predicate, written, template)?;
        if indirect_self {
            for &(source, _) in &self.predicates[start..] {
                self.checker.record_indirect_self_bound(source);
            }
        }
        Ok(())
    }

    fn lower_signature_predicates(
        &mut self,
        source: Site,
        generics: Children,
        where_clause: Children,
    ) -> Result<()> {
        let original = std::mem::replace(
            &mut self.frames.last_mut().ok_or(Missing("active frame"))?.mode,
            LifetimeMode::Predicate,
        );
        let scoped_facts = self.scoped_facts.take();
        let result = self
            .lower_predicates(source, generics, where_clause)
            .and_then(|_| self.lower_anonymous_input_bounds());
        self.scoped_facts = scoped_facts;
        self.frames.last_mut().ok_or(Missing("active frame"))?.mode = original;
        self.signature_predicates_ready = true;
        result
    }

    fn generic_index(&mut self, site: Site) -> FactResult<u32> {
        let def = self.checker.bindings[&site];
        let frame = self.frames.last_mut().ok_or(Missing("active binder"))?;
        let lifetime = frame
            .names
            .get_mut(&def)
            .ok_or(Missing("generic parameter name"))?;
        lifetime.predicate = true;
        Ok(*lifetime.index.get_or_insert_with(|| {
            let index = frame.next;
            frame.next += 1;
            index
        }))
    }

    fn lower_outlives(
        &mut self,
        site: Site,
        bounds: Children,
        subject: Predicate,
        (subject_binder, subject_lifetime): (bool, bool),
        template: Option<(DefId, TypeId)>,
    ) -> Result<()> {
        self.lower_bound_list(
            site,
            bounds,
            subject,
            (subject_binder, subject_lifetime),
            (template, None),
        )
    }

    fn lower_bound_list(
        &mut self,
        site: Site,
        bounds: Children,
        subject: Predicate,
        (subject_binder, subject_lifetime): (bool, bool),
        (template, opaque): (Option<(DefId, TypeId)>, Option<store::OpaqueId>),
    ) -> Result<()> {
        let first = self.predicates.len();
        let bounds: Vec<_> = self.checker.children(site, bounds).collect();
        for bound in bounds {
            if matches!(self.checker.syntax(bound), Syntax::PreciseCapture(_))
                && matches!(subject, Predicate::Type(ty, _)
                    if matches!(self.checker.typed.types.get(ty), Shape::Opaque(..)))
            {
                continue;
            }
            let Syntax::Bound(relaxed, binders, name, _) = self.checker.syntax(bound) else {
                return Err(self.checker.error(bound, "unsupported outlives bound"));
            };
            let start = self.predicates.len();
            if let Some(binders) = binders {
                if !self.advanced_bounds() {
                    let message = if self.checker.listing.semantics || self.checker.for_lowir {
                        "higher-ranked trait bounds require advanced generic relationships"
                    } else {
                        "unsupported outlives bound"
                    };
                    return Err(self.checker.error(bound, message));
                }
                self.lower_quantified_bound(
                    site,
                    (bound, name),
                    binders,
                    subject,
                    (subject_binder, subject_lifetime),
                    template,
                )?;
            } else {
                self.lower_single_bound(
                    site,
                    (bound, name),
                    relaxed,
                    subject,
                    (subject_binder, subject_lifetime),
                    template,
                )?;
            }
            if let Some(opaque) = opaque
                && matches!(self.predicates.get(start), Some((_, Predicate::ForAll(_))))
            {
                // Callable syntax can introduce the binder through elision.
                // Its trait and output equation share the same bound group.
                self.checker
                    .typed
                    .opaque_returns
                    .as_mut()
                    .ok_or(Missing("opaque return table"))?
                    .record_quantified_group(
                        opaque,
                        start - first..self.predicates.len() - first,
                    )?;
            }
        }
        Ok(())
    }

    fn bound_lifetime_state(&self) -> (u32, u32, u32) {
        (
            self.erased_binders,
            self.bound_lifetime_uses,
            self.written_lifetimes,
        )
    }

    fn record_bound_lifetimes(
        &mut self,
        bound: Site,
        application: traits::Application,
        (subject_binder, subject_lifetime): (bool, bool),
        (binders, parameters, lifetimes): (u32, u32, u32),
    ) {
        // A projection can normalize to a closed argument while the
        // written argument still depends on a lifetime parameter. Keep
        // such a bound for the caller. An explicit 'static stays closed.
        if subject_binder
            || self.erased_binders != binders
            || self.bound_lifetime_uses != parameters && self.checker.closed_trait(application)
        {
            self.checker.record_erased_binder(bound);
        }
        if (subject_lifetime || self.written_lifetimes != lifetimes)
            && let Some(owner) = self.projection_owner
        {
            self.checker
                .generics
                .record_default_lifetime_bound(owner, bound);
        }
    }

    fn lower_single_bound(
        &mut self,
        site: Site,
        (bound, name): (Site, NodeId),
        relaxed: bool,
        subject: Predicate,
        (subject_binder, subject_lifetime): (bool, bool),
        template: Option<(DefId, TypeId)>,
    ) -> Result<()> {
        let name = bound.child(name);
        if !is_lifetime(self.checker, name) {
            let definition = self.checker.resolved_type(name);
            if !relaxed
                && let Predicate::Type(ty, _) = subject
                && let Some(definition) = definition
                && self.checker.graph.def(definition).kind == super::super::Kind::TraitAlias
            {
                if subject_binder {
                    self.checker.record_erased_binder(name);
                }
                return self.lower_trait_alias_bound(name, ty, definition, template);
            }
            if !relaxed
                && let Predicate::Type(ty, _) = subject
                && let Some(definition) = definition
                && self.checker.trait_bound_identity(definition)
            {
                if self.advanced_bounds() {
                    self.check_call_bound_syntax(name, definition)?;
                    let source_output = self.source_call_bound_output(name, definition);
                    if source_output.is_some()
                        || self.checker.graph.call_trait(definition).is_some()
                    {
                        return self.lower_call_trait_bound(
                            (bound, name),
                            ty,
                            (definition, source_output),
                            template,
                            false,
                        );
                    }
                }
                let before = self.bound_lifetime_state();
                let outer = std::mem::replace(
                    &mut self.projection_requirement,
                    ProjectionRequirement::Bound(name),
                );
                let application = self.trait_application_and_constraints(name, ty, definition);
                self.projection_requirement = outer;
                let (application, constraints) = application?;
                let Syntax::Bound(_, _, _, constant) = self.checker.syntax(bound) else {
                    unreachable!()
                };
                self.checker.record_const_bound(
                    self.projection_owner,
                    bound,
                    constant,
                    application,
                    false,
                )?;
                self.record_bound_lifetimes(
                    bound,
                    application,
                    (subject_binder, subject_lifetime),
                    before,
                );
                self.predicates.push((bound, Predicate::Trait(application)));
                self.retain_trait_predicate_template(template);
                self.lower_trait_constraints(constraints, application)?;
            } else {
                if subject_binder {
                    self.checker.record_erased_binder(bound);
                }
                let start = self.predicates.len();
                self.check_capability_bound(bound, name, subject)?;
                if self.predicates.len() != start {
                    self.retain_trait_predicate_template(template);
                }
            }
            return Ok(());
        }
        if relaxed {
            return Err(self.checker.error(bound, "unsupported outlives bound"));
        }
        let shorter = self.lifetime(name, Some(name))?;
        let predicate = match subject {
            Predicate::Region(longer, _) => Predicate::Region(longer, shorter),
            Predicate::Type(ty, _) => Predicate::Type(ty, shorter),
            Predicate::WellFormed(_)
            | Predicate::Capability(..)
            | Predicate::Trait(_)
            | Predicate::ProjectionEq(..)
            | Predicate::ForAll(_) => {
                unreachable!()
            }
        };
        let source = if self.checker.listing.semantics && matches!(predicate, Predicate::Type(..)) {
            bound
        } else {
            site
        };
        self.predicates.push((source, predicate));
        self.retain_trait_predicate_template(template);
        Ok(())
    }

    fn lower(&mut self, site: Site, depth: usize) -> Result<Term> {
        self.lower_type(site, depth, false)
    }

    fn lower_type(&mut self, site: Site, depth: usize, defer_nominal: bool) -> Result<Term> {
        self.lower_type_with_object_default(site, depth, defer_nominal, None)
    }

    fn lower_type_with_object_default(
        &mut self,
        site: Site,
        depth: usize,
        defer_nominal: bool,
        object_default: Option<Region>,
    ) -> Result<Term> {
        if depth >= 256 {
            return Err(self
                .checker
                .error(site, "type elaboration work budget exhausted"));
        }
        let ty = match self.checker.syntax(site) {
            Syntax::InferType if self.local => self.terms.variable(Class::Any),
            Syntax::InferType => {
                return Err(self.checker.error(
                    site,
                    "inference placeholders are not allowed in item signatures",
                ));
            }
            Syntax::NeverType => NEVER.into(),
            Syntax::Qualified(subject, Some(path), member)
                if self.checker.for_lowir || self.checker.inspect_traits =>
            {
                self.qualified_projection(site, (subject, path, member), depth)?
            }
            Syntax::Qualified(subject, None, member)
                if self.checker.for_lowir || self.checker.inspect_traits =>
            {
                self.qualified_inherent_type(site, site.child(subject), site.child(member), depth)?
            }
            Syntax::Name | Syntax::Path(..) => {
                let associated = self.shorthand_inherent_type(site, depth)?;
                if let Some(ty) = match associated {
                    Some(ty) => Some(ty),
                    None => self.own_type_projection(site)?,
                } {
                    return self.push_type_fact(site, ty);
                }
                if let Some(ty) = self.shorthand_trait_projection(site, None, depth)? {
                    return self.push_type_fact(site, ty);
                }
                let def = self
                    .checker
                    .references
                    .get(&site)
                    .copied()
                    .filter(|&def| self.checker.graph.def(def).kind != super::super::Kind::Variant)
                    .ok_or_else(|| {
                        self.checker
                            .error(site, "unsupported type in scalar profile")
                    })?;
                let kind = self.checker.graph.def(def).kind;
                if matches!(
                    kind,
                    super::super::Kind::Trait | super::super::Kind::TraitAlias
                ) {
                    let ty = self.lower_single_trait_object(site, object_default)?;
                    return self.push_type_fact(site, ty);
                }
                if self.elision.reject_const_captures && kind == super::super::Kind::Generic {
                    return Err(self.checker.error(site, CONST_CAPTURE));
                }
                if kind == super::super::Kind::Alias {
                    if self.checker.family(def).is_some() {
                        return Err(self.checker.error(
                            site,
                            "associated family projection requires a complete trait application",
                        ));
                    }
                    self.checker.check_impl_alias_readiness(site, def)?;
                }
                if self.checker.flow.regions
                    && kind == super::super::Kind::Alias
                    && self.checker.typed.definitions[def.index()].is_none()
                {
                    self.checker
                        .complete_alias(def, &mut Terms::default(), &mut Vec::new())?;
                }
                if kind == super::super::Kind::Alias {
                    self.inherit_type_lifetimes(self.checker.graph.def(def).site);
                }
                if kind == super::super::Kind::Generic
                    && self.checker.graph.def(def).namespace == Namespace::Value
                {
                    return Err(self
                        .checker
                        .error(site, "const parameter cannot be used as a type"));
                }
                let mut ty = self.checker.typed.definitions[def.index()].ok_or_else(|| {
                    self.checker
                        .error(site, "unsupported type in scalar profile")
                })?;
                if kind == super::super::Kind::SelfType || self.is_nominal_self(site, kind) {
                    if self.elision.reject_const_captures {
                        self.checker.check_const_self_capture(site, def)?;
                    }
                    if let Some((_, scoped)) = self.scoped_self.filter(|&(owner, _)| owner == def) {
                        ty = scoped;
                    }
                    self.checker.check_self_arguments(site)?;
                    let nesting = u32::try_from(self.frames.len().saturating_sub(1))?;
                    if nesting != 0 {
                        self.substitutions.reset();
                        ty = self.substitutions.rewrite(&mut self.checker.typed.types, ty, 0,
                            &|region, depth| if matches!(region, Region::Bound { depth: owner, .. } if owner >= depth) {
                                regions::substitute::shift(region, nesting)
                            } else { region });
                    }
                } else if self.checker.flow.regions {
                    if kind == super::super::Kind::Alias
                        && matches!(self.checker.typed.types.get(ty), Shape::Projection(member, ..) if member == def && self.checker.typed.types.is_formal_projection(member, ty))
                    {
                        let message = if (self.checker.inspect_traits || self.checker.for_lowir)
                            && matches!(self.checker.syntax(site), Syntax::Path(..))
                        {
                            "shorthand associated types require a bounded parameter or trait Self"
                        } else {
                            "associated type requires a complete trait projection"
                        };
                        return Err(self.checker.error(site, message));
                    }
                    if self.checker.parameterized(def)
                        || self.checker.generics.projection_aliases.contains(&def)
                    {
                        let applied =
                            self.apply_generic_type(site, def, ty, depth, defer_nominal)?;
                        return self.push_type_fact(site, applied);
                    }
                    let applied = self.applied_type(site, def, ty, defer_nominal)?;
                    let Some(resolved) = applied.concrete() else {
                        return self.push_type_fact(site, applied);
                    };
                    ty = resolved;
                    if kind == super::super::Kind::Alias
                        && let Some(&(original, result)) = self
                            .checker
                            .typed
                            .normalized_definitions
                            .as_ref()
                            .and_then(|aliases| aliases.get(&def))
                        && ty == result
                    {
                        self.retain_closed_alias_projection(site, original, result)?;
                    }
                }
                if let Shape::Primitive(Primitive::Float(kind)) = self.checker.typed.types.get(ty)
                    && self.checker.references.get(&site).is_some_and(|&def| {
                        self.checker.graph.def(def).kind == super::super::Kind::Primitive
                    })
                    && !self.checker.wide_float_allowed(site, kind, false)?
                {
                    // A literal's separate gate reports at the literal when
                    // both the literal and its annotation need the feature.
                    self.checker.ungated_wide_type.get_or_insert(site);
                }
                ty.into()
            }
            Syntax::Type(flavor, list) => self.shape(site, flavor, list, depth)?,
            Syntax::FieldRepresentation(base, path) => {
                self.field_representation(site, site.child(base), site.child(path), depth)?
            }
            Syntax::TraitType(false, bounds)
                if self.checker.for_lowir || self.checker.inspect_traits =>
            {
                self.lower_object_type(site, bounds, object_default)?
            }
            Syntax::TraitType(false, bounds) => {
                self.check_erased_self_defaults(site, bounds)?;
                return Err(self.checker.error(site, "unsupported type annotation"));
            }
            Syntax::TraitType(true, _)
                if self.opaque_result_frame == Some(self.frames.len())
                    && let Some(owner) = self.projection_owner
                    && let Some(ty) = self.lower_opaque_return(owner, site)? =>
            {
                ty.into()
            }
            Syntax::TraitType(true, _) if let Some(ty) = self.anonymous_input(site)? => ty.into(),
            Syntax::FunctionType(id) => {
                let signature = &self
                    .checker
                    .graph
                    .modules
                    .file(site.file)
                    .arena
                    .items
                    .function_types[id as usize];
                let pointer_abi = if signature.external {
                    super::linkage::callable_convention(self.checker.graph, site, signature.abi)
                        .filter(|abi| {
                            !(abi.uses_sysv() || abi.uses_win64())
                                || self.checker.requests.bodies && *abi == Abi::C
                                || self.checker.inspect_traits
                                || self.checker.for_lowir
                                || self.checker.library.is_some()
                        })
                } else {
                    None
                };
                if signature.external && pointer_abi.is_none() {
                    return Err(self.checker.error(
                        site,
                        "foreign signatures are outside the type inspection profile",
                    ));
                }
                let abi = pointer_abi.unwrap_or(Abi::Rust);
                self.checker.check_callable_abi(site, signature.abi, abi)?;
                let mut parameters = Vec::new();
                let mut variadic = false;
                for param in self
                    .checker
                    .children(site, signature.parameters)
                    .filter_map(|param| self.checker.graph.unwrapped(param))
                {
                    if self.checker.variadic_parameter(param) {
                        variadic = true;
                        break;
                    }
                    let Some((_, _, ty)) = self.checker.syntax(param).field() else {
                        return Err(self
                            .checker
                            .error(param, "unsupported function-pointer parameter"));
                    };
                    parameters.push(InputType::Annotation(param.child(ty)));
                }
                if variadic {
                    self.checker.check_variadic_signature(site, abi, false)?;
                }
                let (signature, _, original) = self.signature(
                    Signature {
                        source: site,
                        generics: signature.binders.unwrap_or_default(),
                        parameters,
                        result: signature.result.map(|node| site.child(node)),
                        unsafe_: signature.unsafe_,
                        abi,
                        variadic,
                        asynchronous: false,
                        kind: SignatureKind::Pointer,
                        receiver_parameters: None,
                        declaration: None,
                    },
                    depth,
                    Children::default(),
                    None,
                )?;
                if abi == Abi::RustCall
                    && !matches!(signature.concrete().map(|ty| self.checker.typed.types.get(ty)),
                        Some(Shape::Function { parameters, .. })
                            if super::linkage::rust_call_inputs(&self.checker.typed.types, parameters)
                                .is_some_and(|(prefix, _)| prefix.len() <= 1))
                {
                    return Err(self
                        .checker
                        .error(site, "rust-call pointer requires a final tuple argument"));
                }
                if let (Some(original), Some(result)) = (original, signature.concrete()) {
                    self.checker
                        .typed
                        .retain_normalized_node(site, original, result);
                }
                signature
            }
            Syntax::Group(inner)
            | Syntax::Attributed(_, _, inner)
            | Syntax::Expansion(_, Some(inner)) => {
                let inner = site.child(inner);
                let ty = self.lower_type_with_object_default(
                    inner,
                    depth + 1,
                    defer_nominal,
                    object_default,
                )?;
                if let Some(pair) = self.checker.typed.normalized_node(inner) {
                    self.checker
                        .typed
                        .retain_normalized_node(site, pair.0, pair.1);
                }
                ty
            }
            _ => {
                return Err(self.checker.error(site, "unsupported type annotation"));
            }
        };
        self.push_type_fact(site, ty)
    }

    fn push_type_fact(&mut self, site: Site, term: Term) -> Result<Term> {
        if let Some(scopes) = &mut self.scoped_facts
            && let Some(ty) = term.concrete()
            && self.checker.typed.types.has_regions(ty)
            && self.checker.typed.types.contains_projection(ty)
        {
            scopes.push((
                self.facts.len(),
                output_index(self.frames.len().saturating_sub(1))?,
            ));
        }
        self.facts.push((site, term));
        Ok(term)
    }

    fn is_nominal_self(&self, mut site: Site, kind: super::super::Kind) -> bool {
        if !matches!(kind, super::super::Kind::Struct | super::super::Kind::Enum) {
            return false;
        }
        if let Syntax::Path(false, segments) = self.checker.syntax(site) {
            let mut segments = self.checker.children(site, segments);
            let Some(only) = segments.next() else {
                return false;
            };
            if segments.len() != 0 {
                return false;
            }
            site = only;
        }
        if let Syntax::Applied(head, ..) = self.checker.syntax(site) {
            site = site.child(head);
        }
        // Resolution binds nominal `Self` directly to the declaration.
        // Lower its already-applied type, never elide or default arguments.
        matches!(self.checker.syntax(site), Syntax::Name) && self.checker.name(site) == "Self"
    }

    fn applied_type(
        &mut self,
        site: Site,
        def: DefId,
        ty: TypeId,
        defer_nominal: bool,
    ) -> Result<Term> {
        if self
            .checker
            .graph
            .atomic
            .as_deref()
            .is_some_and(|atomic| atomic.storage == def)
            && path_arguments(self.checker, site, false)?.is_some_and(|args| !args.is_empty())
        {
            return Err(self.checker.error(site, "too many generic arguments"));
        }
        let explicit = path_lifetimes(self.checker, site, false)?.unwrap_or_default();
        let arguments = self.nominal_lifetime_arguments(site, def, ty, &explicit, false)?;
        if let Shape::Aggregate(owner, index, _, _) = self.checker.typed.types.get(ty)
            && !arguments.is_empty()
            && self.checker.graph.def(def).kind != super::super::Kind::Alias
        {
            let types = &mut self.checker.typed.types;
            if defer_nominal && arguments.iter().any(|&region| region != Region::Static) {
                let regions = types.region_lists.intern(&arguments);
                return Ok(self.terms.defer_nominal(owner, index, regions, &[]));
            }
            return Ok(types.aggregate(owner, index, &arguments).into());
        }
        let result = self.substitute_nominal_lifetimes(def, ty, &arguments);
        self.check_deferred_object_alias(site, def, result)?;
        Ok(result.into())
    }

    fn nominal_lifetime_arguments(
        &mut self,
        site: Site,
        def: DefId,
        ty: TypeId,
        explicit: &[Site],
        written_alias_slots: bool,
    ) -> Result<Vec<Region>> {
        let arity = self
            .checker
            .typed
            .contracts
            .arities
            .get(&def)
            .copied()
            .unwrap_or(0) as usize;
        if !explicit.is_empty() && explicit.len() != arity {
            return Err(self
                .checker
                .error(site, "incorrect number of lifetime arguments"));
        }
        if arity == 0 {
            return Ok(Vec::new());
        }
        let mut arguments = Vec::with_capacity(arity);
        // Alias arguments contribute to syntax-level elision even when the
        // expanded type does not retain them.
        let alias = self.checker.graph.def(def).kind == super::super::Kind::Alias;
        if alias && !self.checker.typed.contracts.alias_uses.contains_key(&def) {
            let mut used = vec![false; arity];
            let mut walk = regions::types::Walk::default();
            for &region in &walk.summary(&self.checker.typed, ty).free {
                if let Region::Bound { depth: 0, index } = region {
                    used[index as usize] = true;
                }
            }
            if walk.exhausted {
                return Err(self
                    .checker
                    .error(site, "region contract work budget exhausted"));
            }
            self.checker.typed.contracts.alias_uses.insert(def, used);
        }
        for index in 0..arity {
            let name = explicit.get(index).copied();
            let erased = alias && !self.checker.typed.contracts.alias_uses[&def][index];
            let source = if written_alias_slots {
                name.unwrap_or(site)
            } else {
                site
            };
            arguments.push(self.argument_lifetime(source, name, erased)?);
        }
        Ok(arguments)
    }

    fn substitute_nominal_lifetimes(
        &mut self,
        _def: DefId,
        ty: TypeId,
        arguments: &[Region],
    ) -> TypeId {
        self.substitutions
            .nominal(&mut self.checker.typed.types, ty, arguments)
    }

    fn argument_lifetime(
        &mut self,
        site: Site,
        name: Option<Site>,
        erased: bool,
    ) -> Result<Region> {
        if !erased {
            return self.lifetime(site, name);
        }
        let def = name
            .and_then(|name| self.checker.references.get(&name))
            .copied();
        let was_input = def.map(|def| {
            self.frames
                .iter()
                .find_map(|frame| frame.names.get(&def).map(|l| l.input))
                .unwrap_or(false)
        });
        let region = self.lifetime(site, name)?;
        if let Some((def, was_input)) = def.zip(was_input)
            && let Some(bound) = self
                .frames
                .iter_mut()
                .find_map(|frame| frame.names.get_mut(&def))
        {
            bound.input = was_input;
        }
        Ok(region)
    }

    fn tuple_type(
        &mut self,
        site: Site,
        list: Children,
        depth: usize,
        signature: Option<(DefId, DefId, &[Term])>,
    ) -> Result<Term> {
        let nodes: Vec<_> = self.checker.children(site, list).collect();
        let mut elements = Vec::with_capacity(nodes.len());
        for &child in &nodes {
            elements.push(self.lower(child, depth)?);
        }
        if let Some((owner, method, inputs)) = signature {
            let binders = self.frames.last().ok_or(Missing("active frame"))?.next;
            self.checker
                .retain_inherited_header_input(owner, method, binders, inputs, &elements)?;
        }
        let ty = self.structure(Shape::Tuple(List::EMPTY), &elements);
        self.retain_original_tuple(site, ty, &nodes);
        Ok(ty)
    }

    fn shape(
        &mut self,
        site: Site,
        flavor: TypeFlavor,
        list: Children,
        depth: usize,
    ) -> Result<Term> {
        let depth = depth + 1;
        if matches!(flavor, TypeFlavor::Tuple) {
            return self.tuple_type(site, list, depth, None);
        }
        let mut nodes = self.checker.children(site, list);
        let first = nodes.next().ok_or(Missing("syntax node"))?;
        let second = nodes.next();
        drop(nodes);
        let shape = match flavor {
            TypeFlavor::Ref | TypeFlavor::RefMut => {
                let region = self.lifetime(site, second.map(|_| first))?;
                // A function pointer written in a local annotation still
                // introduces a binder. In fn(&dyn Trait), the object's
                // default is that reference lifetime, not another input.
                let object_default =
                    (!self.local || second.is_some() || matches!(region, Region::Bound { .. }))
                        .then_some(region);
                let referent = self.lower_type_with_object_default(
                    second.unwrap_or(first),
                    depth,
                    false,
                    object_default,
                )?;
                Shape::Reference(matches!(flavor, TypeFlavor::RefMut), region, referent)
            }
            TypeFlavor::Slice => Shape::Slice(self.lower(first, depth)?),
            TypeFlavor::Array => {
                let element = self.lower(first, depth)?;
                self.array_type(site, second.ok_or(Missing("second operand"))?, element)?
            }
            TypeFlavor::PointerConst | TypeFlavor::PointerMut => Shape::Pointer(
                matches!(flavor, TypeFlavor::PointerMut),
                self.lower(first, depth)?,
            ),
            TypeFlavor::Pattern => {
                let base = self.lower(first, depth)?;
                let pattern = if let Some(pattern) = second {
                    let scalar = base.concrete().ok_or_else(|| {
                        self.checker
                            .error(first, "pattern requires a concrete scalar base")
                    })?;
                    Some(self.checker.lower_type_pattern(pattern, scalar)?)
                } else {
                    None
                };
                Shape::Pattern(base, pattern)
            }
            TypeFlavor::Tuple => unreachable!(),
        };
        let ty = self.structure(shape, &[]);
        let child = if matches!(flavor, TypeFlavor::Ref | TypeFlavor::RefMut) {
            second.unwrap_or(first)
        } else {
            first
        };
        self.retain_original_type(site, child, ty);
        Ok(ty)
    }

    fn structure(&mut self, shape: Shape<Term>, children: &[Term]) -> Term {
        self.terms
            .structure(&mut self.checker.typed.types, shape, children)
    }

    fn lifetime(&mut self, site: Site, name: Option<Site>) -> Result<Region> {
        self.lifetime_with_origin(site, name, RegionOrigin::Annotation)
    }

    fn lifetime_with_origin(
        &mut self,
        site: Site,
        name: Option<Site>,
        origin: RegionOrigin,
    ) -> Result<Region> {
        self.written_lifetimes += 1;
        let named = name.filter(|&name| self.checker.name(name) != "_");
        if let Some(name) = named {
            if self.checker.flow.regions
                && !is_lifetime(self.checker, name)
                && !matches!(self.checker.syntax(name), Syntax::Receiver(..))
            {
                return Err(self.checker.error(name, "invalid lifetime syntax"));
            }
            let region = if self.checker.name(name) == "static" {
                Region::Static
            } else {
                self.bound_lifetime_uses += 1;
                let def = self
                    .checker
                    .references
                    .get(&name)
                    .ok_or_else(|| self.checker.error(name, "unresolved lifetime"))?;
                let depth = self.frames.len();
                let (frame_index, frame) = self
                    .frames
                    .iter_mut()
                    .enumerate()
                    .rev()
                    .find(|(index, frame)| {
                        (!self.elision.reject_const_captures || *index != 0)
                            && (frame.names.contains_key(def)
                                || frame
                                    .enclosing_closure_names
                                    .as_ref()
                                    .is_some_and(|names| names.contains_key(def)))
                    })
                    .ok_or_else(|| {
                        let message = if self.elision.reject_const_captures {
                            CONST_CAPTURE
                        } else {
                            "unsupported lifetime"
                        };
                        self.checker.error(name, message)
                    })?;
                let index = if let Some(lifetime) = frame.names.get_mut(def) {
                    lifetime.input |= matches!(frame.mode, LifetimeMode::Input);
                    lifetime.output |= matches!(frame.mode, LifetimeMode::Output);
                    lifetime.predicate |= matches!(frame.mode, LifetimeMode::Predicate);
                    // Number by use within the owning binder, independent of
                    // the spelling or ordering of its explicit declarations.
                    *lifetime.index.get_or_insert_with(|| {
                        let index = frame.next;
                        frame.next += 1;
                        index
                    })
                } else {
                    frame
                        .enclosing_closure_names
                        .as_ref()
                        .ok_or(Missing("enclosing closure names"))?[def]
                };
                Region::Bound {
                    depth: u32::try_from(depth - frame_index - 1)?,
                    index,
                }
            };
            if let Some(frame) = self.frames.last_mut()
                && matches!(
                    frame.mode,
                    LifetimeMode::Input | LifetimeMode::ClosureContextInput
                )
            {
                frame.observe(region);
            }
            return Ok(region);
        }
        let Some(frame) = self.frames.last_mut() else {
            return if self.elision.static_lifetime {
                Ok(Region::Static)
            } else {
                Err(self.checker.error(site, "missing lifetime specifier"))
            };
        };
        match frame.mode {
            LifetimeMode::Input | LifetimeMode::ImplHeader => {
                let index = frame.allocate();
                let region = Region::Bound { depth: 0, index };
                frame.observe(region);
                Ok(region)
            }
            LifetimeMode::Static => Ok(Region::Static),
            LifetimeMode::Alias => Err(self.checker.error(site, "missing lifetime specifier")),
            LifetimeMode::Predicate => Err(self
                .checker
                .error(site, "bound references require explicit named lifetimes")),
            LifetimeMode::Output => frame.candidate.ok_or_else(|| {
                self.checker.error(
                    site,
                    "cannot infer an output lifetime from these parameters",
                )
            }),
            LifetimeMode::ClosureContextInput => {
                let region = self
                    .regions
                    .as_mut()
                    .ok_or_else(|| self.checker.missing(site, "region facts"))?
                    .fresh(&mut self.checker.typed.regions, site, origin);
                frame.observe(region);
                Ok(region)
            }
            LifetimeMode::ClosureOutput => Ok(self
                .regions
                .as_mut()
                .ok_or_else(|| self.checker.missing(site, "region facts"))?
                .fresh(
                    &mut self.checker.typed.regions,
                    site,
                    RegionOrigin::ClosureResult,
                )),
            LifetimeMode::Local => {
                let unit = self
                    .regions
                    .as_mut()
                    .ok_or_else(|| self.checker.missing(site, "region facts"))?;
                if let Some(region) = self.checker.planned_annotation(site, unit.root) {
                    return Ok(region);
                }
                Ok(unit.fresh(&mut self.checker.typed.regions, site, origin))
            }
        }
    }
}

pub(super) fn is_lifetime(checker: &Checker<'_>, site: Site) -> bool {
    if !matches!(checker.syntax(site), Syntax::Name) {
        return false;
    }
    let span = checker.span(site);
    checker
        .graph
        .modules
        .file(site.file)
        .source
        .spelling(span)
        .starts_with('\'')
}

pub(super) fn path_lifetimes(
    checker: &Checker<'_>,
    site: Site,
    variant: bool,
) -> Result<Option<Vec<Site>>> {
    path_arguments(checker, site, variant)?
        .map(|args| {
            args.into_iter()
                .map(|arg| {
                    if is_lifetime(checker, arg) {
                        Ok(arg)
                    } else {
                        Err(checker.error(arg, "invalid lifetime syntax"))
                    }
                })
                .collect()
        })
        .transpose()
}

fn path_arguments(checker: &Checker<'_>, site: Site, variant: bool) -> Result<Option<Vec<Site>>> {
    Ok(path_argument_sites(checker, site, variant)?.map(Iterator::collect))
}

pub(super) fn path_argument_sites<'a>(
    checker: &'a Checker<'_>,
    site: Site,
    variant: bool,
) -> Result<Option<impl ExactSizeIterator<Item = Site> + 'a>> {
    if matches!(checker.syntax(site), Syntax::Applied(..)) {
        return Ok(segment_arguments(checker, site));
    }
    let Syntax::Path(_, segments) = checker.syntax(site) else {
        return Ok(None);
    };
    let mut segments = checker.children(site, segments).rev();
    let applied = |segment| segment_arguments(checker, segment);
    let mut selected = segments.next().and_then(applied);
    let manual = checker
        .graph
        .manually_drop
        .as_ref()
        .is_some_and(|header| checker.references.get(&site) == Some(&header.0.new));
    if manual {
        if selected.as_ref().is_some_and(|args| args.len() != 0) {
            return Err(checker.error(site, "incorrect number of type and const arguments"));
        }
        selected = segments.next().and_then(applied);
    } else if variant && let Some(owner) = segments.next().and_then(applied) {
        if selected.as_ref().is_some_and(|args| args.len() != 0) {
            return Err(checker.error(
                site,
                "lifetime arguments cannot occur on both enum and variant",
            ));
        }
        selected = Some(owner);
    }
    reject_unselected_arguments(checker, site, segments)?;
    Ok(selected)
}

impl Checker<'_> {
    pub(super) fn body_lifetime(
        &mut self,
        regions: &mut RegionUnit,
        binder: &mut Option<Binder>,
        site: Site,
        name: Site,
    ) -> Result<Region> {
        let mut terms = Terms::default();
        let mut facts = Vec::new();
        let mut annotation =
            Annotation::new(self, &mut terms, &mut facts, Some(regions), binder.take());
        let region = annotation.lifetime(site, Some(name));
        *binder = annotation.frames.pop();
        region
    }
}
