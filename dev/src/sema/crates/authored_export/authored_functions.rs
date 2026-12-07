//! Required members retain absence; every actual provided body reserves one original.
mod formals;
use super::{
    DeclarationRef, Declarations, DefId, OwnerKind, Report, Stage, canonical_nodes::Context, g, s,
};
use crate::{
    support::crates::owner_catalog::{BodyKind, BodyOwner, BodyRef},
    support::{bindings::LangItem, constness::Constness, hash::HashMap, retained},
    types::Kind,
};

#[derive(Default)]
pub(super) struct Index {
    pub(super) bodies: HashMap<DefId, BodyRef>,
    pub(super) contexts: Vec<Context>,
    pub(super) originals: Vec<Option<(s::Original, s::BodyInputs)>>,
    pub(super) headers: HashMap<crate::types::ItemId, u32>,
    pub(super) exact: bool,
    pub(super) callable_effects: bool,
    pub(super) conversions: bool,
}

pub(super) fn opening_binder(
    header: &s::FunctionHeader,
    binders: &[s::Binder],
) -> Result<(g::BinderRef, u32), &'static str> {
    let binder = header.callable.binder;
    // Captured and early slots come from the application; a Call opens
    // only the callable's late-bound slots.
    let frame = binders
        .get(binder.0 as usize)
        .ok_or("source callable frame is unknown")?;
    if header.regions.captures > frame.count {
        return Err("source callable captures exceed its public frame");
    }
    let count = header
        .regions
        .late
        .end
        .checked_sub(header.regions.late.start)
        .ok_or("source callable late slot range is invalid")?;
    Ok((binder, count))
}

impl Stage {
    pub(crate) fn callable_binder(
        &mut self,
        item: crate::types::ItemId,
    ) -> Result<(g::BinderRef, u32), &'static str> {
        self.charge(3)?;
        let Some(&index) = self.functions.headers.get(&item) else {
            if self.bootstrap_bindings() {
                return self.dependency_callable_binder(DefId(item.0));
            }
            return Err("source call target has no staged actual function header");
        };
        let header = self
            .rows
            .functions
            .get(index as usize)
            .ok_or("source callable header index is stale")?;
        opening_binder(header, &self.rows.binders)
    }
    pub(super) fn functions(
        &mut self,
        report: &Report,
        facts: &mut Declarations,
        identity: &crate::support::crates::CrateIdentity,
        constants: &[DefId],
    ) -> Result<(), &'static str> {
        let mut count = 0usize;
        let mut constants = constants.iter().copied().peekable();
        for index in 0..self.definitions.len() {
            self.charge(1)?;
            let definition =
                DefId(u32::try_from(index).map_err(|_| "source function identity overflow")?);
            if constants.peek() == Some(&definition) {
                constants.next();
                self.reserve_constant_original(facts, definition)?;
            }
            let Some(&index) = facts.function_indices.get(&definition) else {
                if self.generated_bodies()
                    && let Some(declaration) = self.definitions[index]
                    && report.resolution.definitions[index].kind
                        == crate::resolve::model::DefKind::GeneratorBlock
                {
                    self.generated_resumption(report, facts, identity, definition, declaration)?;
                }
                continue;
            };
            let function = *facts
                .functions
                .get(index)
                .ok_or("source function header index is stale")?;
            if function.definition != definition {
                return Err("source function header index names another declaration");
            }
            let named = facts
                .foreign
                .as_deref()
                .and_then(|registry| registry.function(definition))
                .is_some_and(|function| {
                    function.naming != crate::support::linkage::Naming::Rust
                        || function.linkage != crate::support::linkage::Linkage::Internal
                });
            let targeted = facts.target_feature_functions.contains_key(&definition);
            if named && (targeted || !self.exact_linkage()) || targeted && !self.body_nodes() {
                return Err(
                    "source named/foreign/target-feature function metadata requires its wider profile",
                );
            }
            if targeted {
                target_feature_form(facts, &function, self.declaration_policies())?;
            }
            if !self.declaration_policies()
                && facts
                    .source_bindings
                    .as_deref()
                    .map(|c| c.intrinsic_kind(definition))
                    .transpose()?
                    .flatten()
                    .is_some_and(|kind| {
                        matches!(
                            kind,
                            crate::support::bindings::SourceIntrinsic::ArithOffset
                                | crate::support::bindings::SourceIntrinsic::Declaration(_)
                                | crate::support::bindings::SourceIntrinsic::UncheckedSub
                                | crate::support::bindings::SourceIntrinsic::SubWithOverflow
                                | crate::support::bindings::SourceIntrinsic::ColdPath
                                | crate::support::bindings::SourceIntrinsic::TransmuteUnchecked
                        )
                    })
            {
                return Err(
                    "source intrinsic declaration semantics require a wider metadata profile",
                );
            }
            let declaration = self.declaration(definition)?;
            if !self.declaration_policies()
                && matches!(
                    facts
                        .promotable_contract(report, definition)
                        .map_err(|_| "source promotion header validation failed")?,
                    crate::sema::header_attributes::ContractKnowledge::KnownPresent(_)
                )
            {
                return Err(
                    "source promotable declaration transport requires its wider metadata profile",
                );
            }
            self.prepare_signature_arena(facts, function.signature)?;
            self.function(report, facts, &function, declaration)?;
            self.exact_callable(report, facts, &function, declaration)?;
            if self.declaration_policies()
                && let Some(header) = self.rows.functions.last()
                && s::nested_original(&self.rows.declarations, header).is_some()
            {
                self.install_private_symbol(facts, identity, definition)?;
            }
            count = count
                .checked_add(1)
                .ok_or("source function count overflow")?;
        }
        if count != facts.functions.len() {
            return Err("source function index omitted an actual declaration header");
        }
        if constants.next().is_some() {
            return Err("source original index omitted an actual constant initializer");
        }
        Ok(())
    }

    fn function(
        &mut self,
        report: &Report,
        facts: &Declarations,
        function: &crate::sema::model::Function,
        declaration: DeclarationRef,
    ) -> Result<(), &'static str> {
        let scheme = facts
            .lifetimes
            .functions
            .get(&function.definition)
            .ok_or("source function has no completed lifetime scheme")?;
        // Captures come from the actual associated declaration. A method
        // never introduces another set of slots for the same lifetimes.
        let captured = self.body_nodes()
            && facts
                .generics
                .parents
                .get(&function.definition)
                .is_some_and(|&owner| {
                    declared_captures(facts, owner, self.declaration_policies())
                        == Some(scheme.captures)
                });
        if scheme.captures != 0 && !captured
            || (!scheme.early.is_empty() && !self.declaration_policies())
        {
            return Err(
                "source function early/captured callable frame transport is not implemented",
            );
        }
        let parent = Context {
            owner: declaration,
            frame: None,
            body: None,
        };
        let regions = self.declaration_policies().then_some(scheme.total);
        let (signature, kind) = self.original_shape(facts, function)?;
        let (original, context) = self.signature(facts, signature, parent, false, regions)?;
        if self.rows.binders[original.binder.0 as usize].count != scheme.total {
            return Err("source original signature differs from its actual lifetime scheme");
        }
        if self.declaration_policies() && facts.opaques.owners.contains_key(&function.definition) {
            self.record_opaque_context(function.definition, context)?;
        }
        let Some(Kind::FunctionItem {
            item, signature, ..
        }) = facts
            .definitions
            .get(function.definition.0 as usize)
            .copied()
            .flatten()
            .and_then(|ty| facts.types.kind(ty))
        else {
            return Err("source function has no actual public callable declaration");
        };
        if item.0 != function.definition.0 {
            return Err("source public callable belongs to another declaration");
        }
        let (callable, _) = self.signature(facts, signature, parent, true, regions)?;
        let regions = self.function_regions(scheme, context)?;
        let inputs = self.function_inputs(facts, function.definition, context)?;
        let (formals, receiver) = self.formals(report, facts, function, context)?;
        let body = self.function_body(report, facts, function, context, original.result, kind)?;
        // Lexical containment is already in Declaration.definition.parent.
        // This is the distinct actual associated owner, not the root module.
        let parent = self.associated_parent(facts, function.definition)?;
        let header = s::FunctionHeader {
            declaration,
            scope: declaration,
            parent,
            callable,
            original,
            regions,
            inputs,
            declared_inputs: u32::try_from(
                facts
                    .generics
                    .declared_predicates(function.definition)
                    .len(),
            )
            .map_err(|_| "source declared clause count overflow")?,
            formals,
            receiver,
            constness: self.function_constness(report, facts, function)?,
            body,
        };
        self.record_function_policies(report, facts, function, declaration, body)?;
        self.record_written_override(facts, function, context)?;
        self.retain_function_header(function.definition, header)
    }

    fn retain_function_header(
        &mut self,
        definition: DefId,
        header: s::FunctionHeader,
    ) -> Result<(), &'static str> {
        self.reserve(4 * size_of::<s::FunctionHeader>())?;
        self.reserve(retained::new_map::<crate::types::ItemId, u32>(1))?;
        let row = u32::try_from(self.rows.functions.len())
            .map_err(|_| "source function header table overflow")?;
        if self
            .functions
            .headers
            .insert(crate::types::ItemId(definition.0), row)
            .is_some()
        {
            return Err("source function header has duplicate actual identity");
        }
        self.rows.functions.push(header);
        Ok(())
    }

    fn generated_resumption(
        &mut self,
        report: &Report,
        facts: &mut Declarations,
        identity: &crate::support::crates::CrateIdentity,
        definition: DefId,
        declaration: DeclarationRef,
    ) -> Result<(), &'static str> {
        let source = report.resolution.definitions[definition.0 as usize]
            .node
            .ok_or("source resumable declaration has no defining expression")?;
        let block = facts
            .generator_block(source)
            .filter(|block| block.body.owner == definition && block.body.origin == source.into())
            .ok_or("source resumable declaration lacks its checked body")?;
        let resumable = &block.body;
        let signature = resumable.signature;
        let result = resumable.result;
        let kind = if resumable.iteration().is_some() {
            s::ResumableKind::Iterator
        } else {
            s::ResumableKind::Coroutine
        };
        let written = if resumable.initial_parameter {
            Some(
                block
                    .coroutine
                    .ok_or("source resumption lost its written parameters")?
                    .parameters,
            )
        } else {
            None
        };
        let initial = u32::from(written.is_some());
        let captured = resumable.captures(&facts.types)?.len();
        self.prepare_signature_arena(facts, signature)?;
        self.prepare_type_arena(facts, result)?;
        let parent = Context {
            owner: declaration,
            frame: None,
            body: None,
        };
        let (original, context) = self.signature(facts, signature, parent, false, Some(0))?;
        self.record_opaque_context(definition, context)?;
        let mut callable = original;
        callable.parameters.end = callable
            .parameters
            .end
            .checked_sub(initial)
            .filter(|end| *end >= callable.parameters.start)
            .ok_or("source resumable constructor lost its capture formals")?;
        callable.result = self.ty(facts, result, context)?;
        let regions =
            self.function_regions(&crate::sema::lifetimes::FunctionRegions::empty(), context)?;
        let inputs = self.function_inputs(facts, definition, context)?;
        let formals = self.resumable_formals(report, facts, source, written, captured)?;
        let body = self.reserve_original(definition, context, kind.body_kind())?;
        let header = s::FunctionHeader {
            declaration,
            scope: declaration,
            parent: None,
            callable,
            original,
            regions,
            inputs,
            declared_inputs: 0,
            formals,
            receiver: None,
            constness: Constness::Ordinary,
            body: s::FunctionBody::GeneratedResumable { body, kind },
        };
        self.retain_function_header(definition, header)?;
        self.install_private_symbol(facts, identity, definition)
    }

    fn record_written_override(
        &mut self,
        facts: &Declarations,
        function: &crate::sema::model::Function,
        context: Context,
    ) -> Result<(), &'static str> {
        if !self.declaration_policies() {
            return Ok(());
        }
        let Some(owner) = facts
            .associated
            .owner(function.definition)
            .and_then(|owner| facts.associated.get(owner))
        else {
            return Ok(());
        };
        if !matches!(
            owner.kind,
            OwnerKind::Impl {
                trait_type: Some(_),
                ..
            }
        ) {
            return Ok(());
        }
        let written = facts.unreduced.written_signature(&facts.types, function);
        if written != function.signature {
            let signature = self.written_signature(facts, written, context)?;
            self.reserve(4 * size_of::<s::WrittenSignature>())?;
            self.cold()?.written_signatures.push(s::WrittenSignature {
                declaration: context.owner,
                signature,
            });
        }
        Ok(())
    }

    fn function_constness(
        &mut self,
        report: &Report,
        facts: &Declarations,
        function: &crate::sema::model::Function,
    ) -> Result<Constness, &'static str> {
        if self.generated_bodies() && facts.authored_async_block_constructor(function.definition)? {
            return Ok(Constness::Ordinary);
        }
        if self.callable_effects() {
            self.charge(if self.conversion_roles() { 20 } else { 4 })?;
            let roles = RequiredRoles {
                conversions: self.conversion_roles(),
                callables: self.body_nodes(),
                declaration_policies: self.declaration_policies(),
            };
            written_constness(report, facts, function, roles)
        } else if facts.is_const_function(function.definition) {
            Ok(Constness::Const)
        } else {
            Ok(Constness::Ordinary)
        }
    }

    fn record_function_policies(
        &mut self,
        report: &Report,
        facts: &Declarations,
        function: &crate::sema::model::Function,
        declaration: DeclarationRef,
        body: s::FunctionBody,
    ) -> Result<(), &'static str> {
        let definition = function.definition;
        let unchecked_const = matches!(body, s::FunctionBody::Original(_))
            && facts.is_const_function(definition)
            && !facts.is_comptime_function(definition)
            && function
                .body
                .map(|source| facts.unchecked_const_body(report, definition, source))
                .transpose()?
                .unwrap_or(false);
        if !self.declaration_policies() {
            if unchecked_const {
                return Err(
                    "source unchecked const-body policy requires a wider transport profile",
                );
            }
            return Ok(());
        }
        if facts.is_comptime_function(definition) {
            self.reserve(4 * size_of::<s::FunctionPolicy>())?;
            self.cold()?.function_policies.push(s::FunctionPolicy {
                declaration,
                kind: s::FunctionPolicyKind::Comptime,
            });
        } else if unchecked_const {
            self.reserve(4 * size_of::<s::FunctionPolicy>())?;
            self.cold()?.function_policies.push(s::FunctionPolicy {
                declaration,
                kind: s::FunctionPolicyKind::UncheckedConstBody,
            });
        }
        if !matches!(body, s::FunctionBody::Intrinsic(_))
            && let Some(catalog) = facts.source_bindings.as_deref()
            && catalog.intrinsic_kind(definition)?.is_some()
        {
            let source_fallback = catalog.uses_source_fallback(definition);
            self.reserve(4 * size_of::<s::DeclaredIntrinsic>())?;
            self.cold()?.declared_intrinsics.push(s::DeclaredIntrinsic {
                declaration,
                source_fallback,
            });
        }
        Ok(())
    }

    fn associated_parent(
        &mut self,
        facts: &Declarations,
        definition: DefId,
    ) -> Result<Option<DeclarationRef>, &'static str> {
        facts
            .associated
            .owner(definition)
            .and_then(|owner| facts.associated.get(owner))
            .map(|owner| {
                let owner = owner.source_owner()?;
                match owner.kind {
                    OwnerKind::Trait { definition, .. } => Ok(definition),
                    OwnerKind::Impl { .. } => Ok(owner.self_definition),
                    OwnerKind::ImportedImpl(_) | OwnerKind::ImportedInherent(_) => {
                        Err("source function cannot acquire imported syntax ownership")
                    }
                }
            })
            .transpose()?
            .map(|owner| self.declaration(owner))
            .transpose()
    }
    fn function_inputs(
        &mut self,
        facts: &Declarations,
        definition: DefId,
        context: Context,
    ) -> Result<g::Range, &'static str> {
        let start =
            u32::try_from(self.rows.clauses.len()).map_err(|_| "source input table overflow")?;
        for input in crate::sema::declaration_inputs::own(
            &facts.generics,
            facts.crates.as_deref(),
            definition,
        )? {
            self.clause(facts, input, context, None)?;
        }
        Ok(g::Range {
            start,
            end: u32::try_from(self.rows.clauses.len())
                .map_err(|_| "source input table overflow")?,
        })
    }

    fn original_shape(
        &self,
        facts: &Declarations,
        function: &crate::sema::model::Function,
    ) -> Result<(crate::types::TypeId, BodyKind), &'static str> {
        if self.generated_bodies()
            && let Some(body) = facts.authored_async_body(function)?
        {
            return Ok((body.signature, BodyKind::Async));
        }
        Ok((function.signature, BodyKind::Function))
    }

    fn function_body(
        &mut self,
        report: &Report,
        facts: &Declarations,
        function: &crate::sema::model::Function,
        context: Context,
        future: g::TypeRef,
        kind: BodyKind,
    ) -> Result<s::FunctionBody, &'static str> {
        let Some(source) = function.body else {
            let kind = facts
                .source_bindings
                .as_deref()
                .map(|catalog| catalog.intrinsic_kind(function.definition))
                .transpose()?
                .flatten();
            if let Some(operation) = s::BodylessIntrinsic::ALL
                .into_iter()
                .find(|operation| kind == Some(operation.kind()))
            {
                return if self.declaration_policies() {
                    Ok(s::FunctionBody::Intrinsic(operation))
                } else {
                    Err("source bodyless intrinsic requires version fourteen")
                };
            }
            return Ok(s::FunctionBody::Absent);
        };
        let body = self.reserve_original(function.definition, context, kind)?;
        if kind == BodyKind::Async {
            return Ok(s::FunctionBody::GeneratedAsync(body));
        }
        if self.compiler_operations()
            && let Some(recipe) = crate::sema::compiler_items::async_operation_recipe(
                report,
                facts,
                function.definition,
            )
            .map_err(
                |_| "source compiler operation failed its authenticated declaration/body contract",
            )?
        {
            if recipe.function.definition != function.definition
                || recipe.body != source
                || recipe.parameters.len() != 1
                || facts.types.kind(recipe.future)
                    != Some(Kind::Opaque(recipe.opaque, recipe.captures))
                || self.ty(facts, recipe.future, context)? != future
            {
                return Err(
                    "compiler operation changed its genuine checked body/constructor identity",
                );
            }
            let output = self.ty(facts, recipe.output, context)?;
            self.reserve(4 * size_of::<s::CompilerOperation>())?;
            let operation = s::CompilerOperationRef(
                u32::try_from(self.rows.compiler_operations.len())
                    .map_err(|_| "compiler operation table overflow")?,
            );
            self.rows.compiler_operations.push(s::CompilerOperation {
                body,
                declaration: context.owner(),
                future,
                output,
                kind: s::CompilerOperationKind::AsyncDropInPlace { target_formal: 0 },
            });
            return Ok(s::FunctionBody::CompilerOperation(operation));
        }
        Ok(s::FunctionBody::Original(body))
    }

    pub(super) fn reserve_original(
        &mut self,
        definition: DefId,
        context: Context,
        kind: BodyKind,
    ) -> Result<BodyRef, &'static str> {
        self.reserve(
            4 * (size_of::<BodyOwner>()
                + size_of::<Context>()
                + size_of::<Option<(s::Original, s::BodyInputs)>>())
                + retained::new_map::<DefId, BodyRef>(1),
        )?;
        let id = BodyRef(
            u32::try_from(self.rows.body_owners.len())
                .map_err(|_| "source original owner table overflow")?,
        );
        if self.functions.bodies.insert(definition, id).is_some() {
            return Err("source declaration has duplicate original bodies");
        }
        self.rows.body_owners.push(BodyOwner {
            declaration: context.owner(),
            parent: None,
            kind,
            ordinal: 0,
        });
        self.functions.contexts.push(Context {
            body: Some(id),
            ..context
        });
        self.functions.originals.push(None);
        Ok(id)
    }

    fn function_regions(
        &mut self,
        scheme: &crate::sema::lifetimes::FunctionRegions,
        context: Context,
    ) -> Result<s::RegionScheme, &'static str> {
        let early_start = u32::try_from(self.rows.region_slots.len())
            .map_err(|_| "source function slot table overflow")?;
        self.reserve(
            scheme
                .early
                .len()
                .saturating_add(scheme.late.len())
                .saturating_mul(4 * size_of::<s::SlotRef>()),
        )?;
        for &(definition, index) in &scheme.early {
            self.charge(1)?;
            let slot = self
                .inputs
                .regions
                .get(&(context.owner, u32::from(index)))
                .copied()
                .ok_or("source callable early slot is not declared by this original")?;
            let expected = Some(self.declaration(definition)?);
            if self
                .rows
                .slots
                .get(slot.0 as usize)
                .is_none_or(|row| row.definition != expected)
            {
                return Err("source callable early slot lost its declared lifetime identity");
            }
            self.rows.region_slots.push(slot);
        }
        let early_end = u32::try_from(self.rows.region_slots.len())
            .map_err(|_| "source function slot table overflow")?;
        let late_start = early_end;
        for &index in &scheme.late {
            self.charge(1)?;
            let slot = self
                .inputs
                .regions
                .get(&(context.owner, u32::from(index)))
                .copied()
                .ok_or("source callable late slot is not declared by this original")?;
            self.rows.region_slots.push(slot);
        }
        let late_end = u32::try_from(self.rows.region_slots.len())
            .map_err(|_| "source function slot table overflow")?;
        Ok(s::RegionScheme {
            total: scheme.total,
            captures: scheme.captures,
            early: g::Range {
                start: early_start,
                end: early_end,
            },
            late: g::Range {
                start: late_start,
                end: late_end,
            },
            bounds: self.region_bounds(&scheme.bounds, context)?,
        })
    }
}

fn declared_captures(facts: &Declarations, definition: DefId, modern: bool) -> Option<u32> {
    let owner = facts.associated.get(facts.associated.owner(definition)?)?;
    match owner.kind {
        OwnerKind::Impl { trait_type, .. }
            if owner.self_definition == definition && (modern || trait_type.is_none()) => {}
        OwnerKind::Trait {
            definition: actual, ..
        } if modern && actual == definition => {}
        _ => return None,
    }
    Some(facts.associated.schema(definition)?.captures)
}

/// Select the callable effects admitted by the artifact's source profile.
#[derive(Clone, Copy)]
struct RequiredRoles {
    conversions: bool,
    callables: bool,
    declaration_policies: bool,
}
fn written_constness(
    report: &Report,
    facts: &Declarations,
    function: &crate::sema::model::Function,
    roles: RequiredRoles,
) -> Result<Constness, &'static str> {
    let ast = &report.package.unit(function.node.file).configured.ast;
    let crate::syntax::ast::Kind::Item(index) = ast.node(function.node.node).kind else {
        return Err("source callable effects require their actual parsed function declaration");
    };
    let crate::syntax::item::ItemKind::Function { flags, .. } = ast
        .items
        .get(index as usize)
        .ok_or("source callable declaration item is missing")?
        .kind
    else {
        return Err("source callable effect owner is not a function");
    };
    if roles.conversions && conditional_trait_member(report, facts, function, roles)? {
        if flags.constant || facts.is_const_function(function.definition) {
            return Err("conditional member changed its written/effective const eligibility");
        }
        return Ok(Constness::Conditional);
    }
    let effective = facts.is_const_function(function.definition);
    if effective
        && !flags.constant
        && roles.declaration_policies
        && (facts.is_comptime_function(function.definition)
            || effective_impl_constness(report, facts, function.definition)?)
    {
        return Ok(Constness::Const);
    }
    if flags.constant != effective {
        return Err("source effective const eligibility requires its actual marker transport");
    }
    Ok(if flags.constant {
        Constness::Const
    } else {
        Constness::Ordinary
    })
}

/// Only the authenticated const impl supplies a method's unwritten effect.
fn effective_impl_constness(
    report: &Report,
    facts: &Declarations,
    definition: DefId,
) -> Result<bool, &'static str> {
    use crate::sema::associated::ImplPolarity;
    let Some(owner) = facts
        .associated
        .owner(definition)
        .and_then(|id| facts.associated.get(id))
    else {
        return Ok(false);
    };
    let OwnerKind::Impl {
        trait_type,
        constant: true,
        polarity,
        ..
    } = owner.kind
    else {
        return Ok(false);
    };
    if trait_type.is_none() {
        return Ok(polarity == ImplPolarity::Positive);
    }
    if polarity == ImplPolarity::Reservation {
        return Ok(true);
    }
    if !polarity.is_positive() {
        return Ok(false);
    }
    let catalog = facts
        .source_bindings
        .as_deref()
        .ok_or("source effective const method lost its actual language catalog")?;
    catalog.require_provider_report(report)?;
    let implementations = facts
        .generics
        .implementations
        .as_deref()
        .ok_or("source effective const method lost its implementation registry")?;
    if !implementations.is_validated(owner.self_definition) {
        return Err("source effective const method requires its validated implementation");
    }
    let implementation =
        implementations.checked_entry(implementations.entry_key(owner.self_definition)?)?;
    let Some((application, Constness::Const)) = implementation.predicate.bound.trait_parts() else {
        return Err("source effective const method changed its actual impl effect");
    };
    let Some(target) = facts.types.trait_application(application) else {
        return Ok(false);
    };
    if implementation.source != owner.source {
        return Ok(false);
    }
    if matches!(
        facts.types.kind(implementation.predicate.ty),
        Some(Kind::Parameter(_))
    ) && crate::sema::compiler_items::for_roles::source_blanket_member(
        facts,
        catalog,
        implementation,
        target.item,
        definition,
    )? {
        return Ok(true);
    }
    Ok(facts.associated.constant_trait(DefId(target.item.0)) == Some(true))
}

/// The actual const trait supplies the declaration's conditional effect. The
/// exact parent and source header remain required for both member forms.
fn conditional_trait_member(
    report: &Report,
    facts: &Declarations,
    function: &crate::sema::model::Function,
    roles: RequiredRoles,
) -> Result<bool, &'static str> {
    let Some(owner_id) = facts.associated.owner(function.definition) else {
        return Ok(false);
    };
    let owner = facts
        .associated
        .get(owner_id)
        .ok_or("conversion member lost its actual associated owner")?;
    let OwnerKind::Trait {
        definition,
        constant: true,
        ..
    } = owner.kind
    else {
        return Ok(false);
    };
    let catalog = facts
        .source_bindings
        .as_deref()
        .ok_or("conversion member lost its actual language catalog")?;
    catalog.require_provider_report(report)?;
    if roles.declaration_policies {
        return policy_conditional_member(report, facts, function, owner_id, owner, definition);
    }
    let mut selected = None;
    if roles.callables {
        for role in [LangItem::FnOnce, LangItem::FnMut, LangItem::Fn] {
            if let Some(found) = catalog.header_role(role)?
                && found.definition == definition
            {
                selected = Some(found);
            }
        }
    }
    let role = match selected {
        Some(role) => role,
        None => catalog
            .header_role(LangItem::From)?
            .ok_or("conditional member requires its actual From declaration")?,
    };
    if role.definition != definition {
        return Err("conditional member belongs to another actual trait");
    }
    if function.body.is_some() {
        return Err("conversion trait defaults require their actual body transport");
    }
    if role.parent.is_some()
        || owner.source != Some(role.origin)
        || facts.associated.owner(role.definition) != Some(owner_id)
    {
        return Err("conversion member changed its actual source trait owner");
    }
    require_trait_function_header(report, function)?;
    Ok(true)
}

fn policy_conditional_member(
    report: &Report,
    facts: &Declarations,
    function: &crate::sema::model::Function,
    owner_id: crate::sema::associated::OwnerId,
    owner: &crate::sema::associated::Owner,
    definition: DefId,
) -> Result<bool, &'static str> {
    let catalog = facts
        .source_bindings
        .as_deref()
        .ok_or("conversion member lost its actual language catalog")?;
    let operator = s::Profile::CONST_BINARY_ROLES
        .into_iter()
        .chain(s::Profile::CONST_DEREF_ROLES)
        .any(|role| {
            catalog
                .language(role)
                .is_some_and(|actual| actual.definition == definition)
        })
        || comparison_trait(catalog, definition)?.is_some();
    if operator && facts.nonconst_trait_member(function.definition)? {
        return Err("source non-const operator method requires its actual policy transport");
    }
    if let Some((_, [_, _, subtract])) = crate::sema::compiler_items::source_range_headers(facts)
        && subtract.definition == function.definition
        && facts.nonconst_trait_member(function.definition)?
    {
        return Err("source RangeSub requires its actual conditional method effect");
    }
    let _ = conditional_definition_trait(report, facts, function, definition)?;
    let _ = required_protocol_trait(facts, function, owner)?;
    if owner.source.is_none() || facts.associated.owner(definition) != Some(owner_id) {
        return Err("conversion member changed its actual source trait owner");
    }
    require_trait_function_header(report, function)?;
    Ok(!facts.nonconst_trait_member(function.definition)?)
}

fn require_trait_function_header(
    report: &Report,
    function: &crate::sema::model::Function,
) -> Result<(), &'static str> {
    let actual = report
        .resolution
        .definitions
        .get(function.definition.0 as usize)
        .ok_or("conversion member lost its actual declaration")?;
    if actual.kind != crate::resolve::model::DefKind::Function || actual.node != Some(function.node)
    {
        return Err("conversion member changed its actual source function header");
    }
    Ok(())
}

fn conditional_definition_trait(
    report: &Report,
    facts: &Declarations,
    function: &crate::sema::model::Function,
    owner: DefId,
) -> Result<Option<crate::resolve::bindings::Declaration>, &'static str> {
    let drop = facts
        .source_bindings
        .as_deref()
        .and_then(|catalog| catalog.language(LangItem::Drop))
        .filter(|role| role.definition == owner);
    if drop.is_some() {
        crate::sema::compiler_items::require_source_drop_contract(report, facts)
            .map_err(|_| "conditional Drop member lost its actual checked trait contract")?;
        if facts.nonconst_trait_member(function.definition)? {
            return Err("source non-const Drop method requires its actual policy transport");
        }
    } else if function.body.is_some() {
        let clone = crate::sema::compiler_items::source_clone_default(
            report,
            facts,
            function.definition,
            owner,
        )?;
        if clone.is_some() {
            return Ok(clone);
        }
        return crate::sema::compiler_items::for_roles::source_default(
            report,
            facts,
            function.definition,
            owner,
        );
    }
    Ok(drop)
}

fn comparison_trait(
    catalog: &crate::sema::compiler_items::Catalog,
    definition: DefId,
) -> Result<Option<crate::resolve::bindings::Declaration>, &'static str> {
    for role in LangItem::COMPARISON_TRAITS {
        if catalog
            .language(role)
            .is_some_and(|actual| actual.definition == definition)
        {
            return catalog.header_role(role);
        }
    }
    Ok(None)
}

fn required_protocol_trait(
    facts: &Declarations,
    function: &crate::sema::model::Function,
    owner: &crate::sema::associated::Owner,
) -> Result<Option<crate::resolve::bindings::Declaration>, &'static str> {
    use crate::resolve::bindings::Declaration;
    let catalog = facts
        .source_bindings
        .as_deref()
        .ok_or("source required method lost its actual language catalog")?;
    let Some((role, declaration)) = LangItem::REQUIRED_TRY_METHODS
        .into_iter()
        .chain(LangItem::REQUIRED_FOR_METHODS)
        .chain([LangItem::CloneFn])
        .filter_map(|role| {
            catalog
                .language(role)
                .map(|declaration| (role, declaration))
        })
        .find(|(_, method)| method.definition == function.definition)
    else {
        return Ok(None);
    };
    if !LangItem::REQUIRED_FOR_METHODS.contains(&role)
        && catalog.header_role(role)? != Some(declaration)
    {
        return Err("source protocol method lost its checked language identity");
    }
    let OwnerKind::Trait { definition, .. } = owner.kind else {
        return Err("source protocol method requires its actual trait owner");
    };
    if declaration.parent != Some(definition)
        || declaration.origin != function.node
        || function.body.is_some()
        || facts.nonconst_trait_member(function.definition)?
    {
        return Err("source protocol method changed its actual required conditional header");
    }
    let origin = owner
        .source
        .ok_or("source protocol method lost its actual trait origin")?;
    Ok(Some(Declaration {
        definition,
        parent: None,
        origin,
    }))
}

#[cfg(test)]
mod effect_storage {
    #[test]
    fn callable_capability_occupies_existing_cold_index_padding() {
        use super::*;
        struct Previous {
            bodies: HashMap<DefId, BodyRef>,
            contexts: Vec<Context>,
            originals: Vec<Option<(s::Original, s::BodyInputs)>>,
            headers: HashMap<crate::types::ItemId, u32>,
            exact: bool,
        }
        let previous = Previous {
            bodies: HashMap::default(),
            contexts: Vec::new(),
            originals: Vec::new(),
            headers: HashMap::default(),
            exact: false,
        };
        assert!(
            previous.bodies.is_empty()
                && previous.contexts.is_empty()
                && previous.originals.is_empty()
                && previous.headers.is_empty()
                && !previous.exact
        );
        assert_eq!(size_of::<Previous>(), size_of::<Index>());
        println!(
            "IndexPrevious={} IndexCurrent={}",
            size_of::<Previous>(),
            size_of::<Index>()
        );
    }
}

#[cfg(test)]
#[path = "../../../../tests/invariants/required_exports.rs"]
mod conditional_tests;

/// Version thirteen writes declared target features only for a free or
/// inherent non-const `unsafe fn` with the Rust ABI, in this order; the first
/// failure wins. Version fourteen also admits safe and `const` free/inherent
/// Rust-ABI target-feature functions. Its canonical signature is always unsafe,
/// so the declared safety is read from the source row.
fn target_feature_form(
    facts: &Declarations,
    function: &crate::sema::model::Function,
    declaration_policies: bool,
) -> Result<(), &'static str> {
    if facts
        .associated
        .owner(function.definition)
        .and_then(|owner| facts.associated.get(owner))
        .is_some_and(|owner| {
            !matches!(
                owner.kind,
                OwnerKind::Impl {
                    trait_type: None,
                    ..
                }
            )
        })
    {
        return Err(
            "source trait member target features require their trait implementation transport",
        );
    }
    if !matches!(
        facts.types.kind(function.signature),
        Some(Kind::Function { convention, .. })
            if convention.abi == crate::types::callable::Abi::Rust
    ) || (!declaration_policies && facts.is_const_function(function.definition))
    {
        return Err("source target-feature function form requires its wider profile");
    }
    if !declaration_policies
        && !crate::sema::target_features::declared_unsafe(facts, function.definition)
    {
        return Err(
            "source safe target-feature function export requires its contextual call policy",
        );
    }
    if crate::sema::target_features::declared_names(facts, function.definition)
        .is_none_or(|mut names| names.next().is_none())
    {
        return Err("unknown source target feature");
    }
    Ok(())
}
