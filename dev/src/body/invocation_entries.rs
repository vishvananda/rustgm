//! Sparse execution entries retain canonical closure identity and receiver permission.
mod borrowed;
pub(crate) use borrowed::item_trait;
mod candidates;
mod matching;
mod shaping;
pub(crate) mod tupled;
mod vtable_entries;
mod vtable_scopes;
pub(crate) use candidates::select_execution;
pub(crate) use matching::source_bindings;
pub(crate) struct SourceBindings {
    pub original: u32,
    pub slots: Vec<(u16, crate::types::RegionId)>,
    pub equalities: Vec<(crate::types::RegionId, crate::types::RegionId)>,
    pub proof: Option<crate::types::lifetime_proof::Obligations>,
}
#[cfg(test)]
#[path = "../../tests/invariants/invocation_entries.rs"]
mod tests;
use super::{
    ir::{Body, Rvalue, ValueId},
    regions::{Contract, Kind, Obligation},
};
use crate::support::hash::HashMap;
use crate::{
    sema::model::Declarations,
    support::call_traits::CallTrait,
    types::{Kind as Type, TypeId, closure::CallKind, instance::Instance, substitute::Bound},
};

/// Construction is private to canonical selection and complete structural matching.
#[derive(Clone, Copy)]
pub struct Entry {
    instance: Instance,
    requested: CallTrait,
    execution: TypeId,
    adapter: Option<crate::types::closure::Adapter>,
}
impl Entry {
    /// A solved storage fold transports data, never a new call or adapter proof.
    pub(crate) fn stored(
        self,
        types: &crate::types::Store,
        instance: Instance,
        execution: TypeId,
        receiver: Option<TypeId>,
    ) -> Result<Self, &'static str> {
        let identity = |ty| match types.kind(ty) {
            Some(Type::Closure { identity, .. }) => Some(identity),
            _ => None,
        };
        if identity(self.instance.ty()).is_none()
            || identity(self.instance.ty()) != identity(instance.ty())
        {
            return Err("stored closure entry changed its actual source identity");
        }
        let adapter = match (self.adapter, receiver) {
            (None, None) => None,
            (Some(_), Some(receiver)) => Some(crate::types::closure::Adapter::for_receiver(
                types,
                instance,
                receiver,
                self.requested,
            )?),
            _ => return Err("stored closure entry changed its adapter selection"),
        };
        let Some(Type::Function {
            parameters,
            bound_regions: 0,
            unsafe_: false,
            convention,
            ..
        }) = types.kind(execution)
        else {
            return Err("stored closure entry lost its opened execution signature");
        };
        let receiver = *types
            .list(parameters)
            .and_then(|p| p.first())
            .ok_or("stored closure entry has no receiver")?;
        if convention != crate::types::callable::Convention::RUST
            || borrowed::subject(types, receiver, self.requested)?
                != adapter.map_or(instance.ty(), crate::types::closure::Adapter::receiver)
        {
            return Err("stored closure entry changed its receiver or ABI");
        }
        Ok(Self {
            instance,
            execution,
            adapter,
            ..self
        })
    }
    /// Mechanical runtime identity; the selected caller debts and sealed bodies
    /// remain the authority for execution, not this descriptor.
    pub(crate) const fn target(self) -> crate::sema::vtable_plans::Captured {
        crate::sema::vtable_plans::Captured {
            instance: self.instance,
            requested: self.requested,
            execution: self.execution,
            adapter: self.adapter,
        }
    }
    #[must_use]
    pub const fn instance(self) -> Instance {
        self.instance
    }
    #[must_use]
    pub const fn requested(self) -> CallTrait {
        self.requested
    }
    #[must_use]
    pub const fn execution(self) -> TypeId {
        self.execution
    }
    #[must_use]
    pub const fn adapter(self) -> Option<crate::types::closure::Adapter> {
        self.adapter
    }
    pub(crate) fn validate_adapter(
        self,
        facts: &mut Declarations,
    ) -> Result<(crate::sema::closures::Body, shaping::Prepared), &'static str> {
        let adapter = self
            .adapter
            .ok_or("entry does not select a receiver adapter")?;
        adapter.validate(&facts.types)?;
        if adapter.instance() != self.instance || adapter.requested() != self.requested {
            return Err("receiver adapter differs from its selected instance");
        }
        let Some(Type::Closure { identity, .. }) = facts.types.kind(self.instance.ty()) else {
            return Err("receiver adapter does not select a closure");
        };
        let source = *facts
            .closures
            .identity(identity)
            .ok_or("missing adapter source")?;
        let Some(Type::Function { parameters, .. }) = facts.types.kind(self.execution) else {
            return Err("receiver adapter entry has no selected signature");
        };
        let receiver = *facts
            .types
            .list(parameters)
            .and_then(|p| p.first())
            .ok_or("receiver adapter entry has no receiver")?;
        if borrowed::subject(&facts.types, receiver, self.requested)? != adapter.receiver() {
            return Err("receiver adapter entry has a different physical receiver");
        }
        let prepared = shaping::prepare(facts, source, self.instance, Some(adapter))?;
        matching::execution(&facts.types, prepared.execution, self.execution)?;
        Ok((source, prepared))
    }
}
#[derive(Clone, Default)]
pub struct Entries {
    values: HashMap<ValueId, Entry>,
    conversions: HashMap<ValueId, [Option<Entry>; 3]>,
    members: HashMap<ValueId, tupled::Member>,
    adapters: bool,
}
impl Entries {
    pub(crate) const fn has_adapters(&self) -> bool {
        self.adapters
    }
    #[must_use]
    pub fn get(&self, value: ValueId) -> Option<Entry> {
        self.values.get(&value).copied()
    }
    pub(crate) fn conversion(&self, value: ValueId) -> Option<[Option<Entry>; 3]> {
        self.conversions.get(&value).copied()
    }
    /// The selected source call-trait member of a call operator on a nominal receiver.
    pub(crate) fn member(&self, value: ValueId) -> Option<tupled::Member> {
        self.members.get(&value).copied()
    }
    pub(crate) fn retained_bytes(&self) -> usize {
        size_of::<Self>()
            .saturating_add(crate::support::retained::map(&self.values))
            .saturating_add(crate::support::retained::map(&self.conversions))
            .saturating_add(crate::support::retained::map(&self.members))
    }
}
/// Members are selected by the caller's own dispatch proof, after closure entries.
pub(crate) fn install_members(
    facts: &Declarations,
    body: &mut Body,
    members: Vec<(ValueId, tupled::Member)>,
) -> Result<(), &'static str> {
    if members.is_empty() {
        return Ok(());
    }
    facts.charge_caller_inputs(
        members.len(),
        members
            .len()
            .saturating_mul(size_of::<(ValueId, tupled::Member)>()),
    )?;
    let entries = body.closure_calls.get_or_insert_with(Default::default);
    for (value, member) in members {
        if entries.values.contains_key(&value) || entries.members.insert(value, member).is_some() {
            return Err("call operator selected both a closure entry and a source member");
        }
    }
    Ok(())
}
pub(crate) fn select(
    facts: &mut Declarations,
    body: &mut Body,
    contract: &mut Contract,
) -> Result<(), &'static str> {
    if body.closure_calls.is_some() {
        return Err("closure entries were selected twice");
    }
    let mut proofs = crate::body::instantiate::ProofCursor::default();
    let mut openings = None;
    for (index, value) in body.values.iter().enumerate() {
        if let Rvalue::Unsize {
            value: operand,
            conversion,
        } = value.kind
        {
            let site = ValueId(u32::try_from(index).map_err(|_| "too many conversion values")?);
            if let Some(selected) = vtable_entries::select(
                facts,
                body,
                contract,
                site,
                operand,
                conversion,
                &mut proofs,
            )? {
                let entries = body.closure_calls.get_or_insert_with(Default::default);
                entries.adapters |= selected
                    .iter()
                    .flatten()
                    .any(|entry| entry.adapter.is_some());
                entries.conversions.insert(site, selected);
            }
            continue;
        }
        let Rvalue::Invoke {
            kind,
            signature,
            arguments,
        } = value.kind
        else {
            continue;
        };
        let receiver = *body
            .arguments(arguments)
            .first()
            .ok_or("closure call has no receiver")?;
        let receiver = body
            .values
            .get(receiver.0 as usize)
            .ok_or("invalid closure call receiver")?
            .ty;
        // Keep the noncaptured path free of additional interned call signatures.
        if candidates::captured(facts, receiver, kind)?.is_none() {
            continue;
        }
        let signature = open_call(facts, signature, &mut openings)?;
        let selected = call_signature(&mut facts.types, receiver, signature, value.ty)?;
        let entry = select_execution(
            facts,
            contract,
            body.source,
            kind,
            receiver,
            selected,
            &mut proofs,
        )?
        .ok_or("captured closure selection changed")?;
        let index = ValueId(u32::try_from(index).map_err(|_| "too many closure call values")?);
        let entries = body
            .closure_calls
            .get_or_insert_with(|| Box::new(Entries::default()));
        entries.adapters |= entry.adapter.is_some();
        entries.values.insert(index, entry);
    }
    Ok(())
}

/// A CFG call records its argument and result types under the signature's
/// empty binder. Its receiver is already in the caller's body scope.
fn open_call(
    facts: &mut Declarations,
    signature: TypeId,
    openings: &mut Option<Bound>,
) -> Result<TypeId, &'static str> {
    if facts.types.escaping_binders(signature) == Some(0) {
        return Ok(signature);
    }
    if !matches!(
        facts.types.kind(signature),
        Some(Type::Function {
            bound_regions: 0,
            ..
        })
    ) {
        return Err("closure call requires an opened safe signature");
    }
    let fold = openings.get_or_insert_with(|| Bound::lower(1));
    let before = fold.steps;
    let opened = fold.signature(&mut facts.types, signature, 0)?;
    facts.body_work.canonical_steps += fold.steps - before;
    Ok(opened)
}

fn shape_execution(
    types: &mut crate::types::Store,
    mut execution: crate::sema::closures::Execution,
    receiver_slot: u32,
    requested: CallTrait,
    preserve_slots: bool,
) -> Result<crate::sema::closures::Execution, &'static str> {
    let required = CallKind::from_trait(requested);
    if !execution.receiver.implements(required) {
        return Err("requested closure entry exceeds its call permission");
    }
    if execution.receiver == required {
        return Ok(execution);
    }
    let Some(Type::Function {
        parameters,
        result,
        convention,
        ..
    }) = types.kind(execution.signature)
    else {
        return Err("closure execution has no callable signature");
    };
    let mut parameters = types
        .list(parameters)
        .ok_or("missing receiver adapter parameters")?
        .to_vec();
    let receiver = if required == CallKind::Once {
        execution.self_ty
    } else {
        types.intern(Type::Reference {
            referent: execution.self_ty,
            mutable: required == CallKind::Mutable,
            region: crate::types::RegionId::bound(
                0,
                u16::try_from(receiver_slot).map_err(|_| "adapter receiver lifetime overflow")?,
            )?,
        })?
    };
    *parameters.first_mut().ok_or("adapter has no receiver")? = receiver;
    if !preserve_slots {
        execution.universals = receiver_slot
            .checked_add(u32::from(required != CallKind::Once))
            .ok_or("adapter universal count overflow")?;
    }
    let parameters = types.intern_list(&parameters)?;
    execution.signature = types.intern(Type::Function {
        parameters,
        result,
        bound_regions: execution.universals,
        convention,
        unsafe_: false,
    })?;
    execution.receiver = required;
    Ok(execution)
}
pub(crate) fn validate_receiver(
    types: &crate::types::Store,
    signature: TypeId,
    self_ty: TypeId,
    adapter: crate::types::closure::Adapter,
) -> Result<(), &'static str> {
    adapter.validate(types)?;
    let Some(Type::Function {
        parameters,
        bound_regions,
        ..
    }) = types.kind(signature)
    else {
        return Err("adapter receiver has no execution signature");
    };
    let receiver = *types
        .list(parameters)
        .and_then(|inputs| inputs.first())
        .ok_or("adapter receiver has no physical input")?;
    if borrowed::subject(types, receiver, adapter.requested())? != self_ty {
        return Err("adapter execution does not retain its receiver Self");
    }
    matching::instance(types, bound_regions, self_ty, adapter.receiver())?;
    Ok(())
}
pub(crate) fn validate_instance(
    types: &crate::types::Store,
    execution: TypeId,
    instance: Instance,
) -> Result<(), &'static str> {
    let Some(Type::Function {
        parameters,
        bound_regions,
        ..
    }) = types.kind(execution)
    else {
        return Err("adapter original source has no execution signature");
    };
    let receiver = *types
        .list(parameters)
        .and_then(|p| p.first())
        .ok_or("adapter original source has no receiver")?;
    let Some(Type::Reference { referent, .. }) = types.kind(receiver) else {
        return Err("adapter original source requires a borrowed receiver");
    };
    matching::instance(types, bound_regions, referent, instance.ty())?;
    Ok(())
}
pub(crate) fn validate_execution(
    types: &crate::types::Store,
    source: crate::sema::closures::Body,
) -> Result<crate::sema::closures::Execution, &'static str> {
    let permission = types
        .closure_kind(source.identity)
        .ok_or("captured closure has no declared call permission")?;
    validate_execution_in_mode(types, source, permission)
}

pub(in crate::body) fn validate_execution_in_mode(
    types: &crate::types::Store,
    source: crate::sema::closures::Body,
    permission: CallKind,
) -> Result<crate::sema::closures::Execution, &'static str> {
    let execution = source
        .execution
        .ok_or("captured closure has no checked execution contract")?;
    if permission != execution.receiver {
        return Err("closure execution permission differs from declaration");
    }
    let Some(Type::Closure {
        identity,
        environment,
        ..
    }) = types.kind(execution.self_ty)
    else {
        return Err("closure execution has no canonical Self");
    };
    if identity != source.identity || environment == TypeId::UNIT {
        return Err("closure execution selects a different or empty environment");
    }
    let Some(Type::Function {
        parameters,
        result,
        bound_regions,
        unsafe_: false,
        convention,
    }) = types.kind(execution.signature)
    else {
        return Err("closure execution has no safe function signature");
    };
    if bound_regions != execution.universals
        || convention != crate::types::callable::Convention::RUST
    {
        return Err("closure execution binder or convention differs");
    }
    let parameters = types
        .list(parameters)
        .ok_or("invalid closure execution parameters")?;
    let (&receiver, tail) = parameters
        .split_first()
        .ok_or("closure execution has no hidden receiver")?;
    let expected = if execution.receiver == CallKind::Once {
        source.universals
    } else {
        source
            .universals
            .checked_add(1)
            .ok_or("closure execution binder overflow")?
    };
    if expected != execution.universals {
        return Err("closure receiver lifetime is not appended after body universals");
    }
    match (execution.receiver, types.kind(receiver)) {
        (CallKind::Once, _) if receiver == execution.self_ty => {}
        (
            CallKind::Shared | CallKind::Mutable,
            Some(Type::Reference {
                referent,
                mutable,
                region,
            }),
        ) if referent == execution.self_ty
            && mutable == (execution.receiver == CallKind::Mutable)
            && region.bound_parts()
                == Some((
                    0,
                    u16::try_from(source.universals)
                        .map_err(|_| "closure receiver lifetime overflow")?,
                )) => {}
        _ => return Err("closure execution receiver differs from its permission"),
    }
    let Some(Type::Function {
        parameters: public,
        result: output,
        unsafe_: false,
        convention: cv,
        ..
    }) = types.kind(source.signature)
    else {
        return Err("closure body has no public proof signature");
    };
    if types.list(public) != Some(tail) || result != output || cv != convention {
        return Err("closure execution changes its public inputs or result");
    }
    Ok(execution)
}
fn call_signature(
    types: &mut crate::types::Store,
    receiver: TypeId,
    signature: TypeId,
    output: TypeId,
) -> Result<TypeId, &'static str> {
    let Some(Type::Function {
        parameters,
        result,
        bound_regions: 0,
        unsafe_: false,
        convention,
    }) = types.kind(signature)
    else {
        return Err("closure call requires an opened safe signature");
    };
    if convention != crate::types::callable::Convention::RUST || result != output {
        return Err("closure call signature differs from its typed result");
    }
    let mut parameters = types
        .list(parameters)
        .ok_or("invalid closure call parameters")?
        .to_vec();
    parameters.insert(0, receiver);
    let parameters = types.intern_list(&parameters)?;
    types.intern(Type::Function {
        parameters,
        result,
        bound_regions: 0,
        unsafe_: false,
        convention,
    })
}

/// Full Self matching supplies the images, but the caller must prove each condition.
fn require_conditions(
    facts: &Declarations,
    identity: crate::types::closure::ClosureId,
    bindings: &matching::Bindings,
    source: crate::body::ir::ProofSite,
    contract: &mut Contract,
) -> Result<usize, &'static str> {
    let conditions = facts
        .closures
        .conditions(identity)
        .ok_or("generic closure call requires checked source execution conditions")?;
    crate::sema::closures::condition_slots::visit(
        conditions,
        |slot| bindings.slots.get(&slot).copied(),
        "closure execution condition has no actual input",
        |pair| {
            contract.obligations.push(Obligation {
                source,
                kind: Kind::Outlives(pair),
            });
        },
    )
}
