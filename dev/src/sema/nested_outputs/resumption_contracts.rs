//! Rebuild the generated result interface from the consumer's canonical declarations.
use super::{GeneratorProtocol, Registry, ResumableBody};
use crate::{
    resolve::{
        body_origin::{BodyOrigin, DeclarationOrigin},
        expansion::Report,
        model::DefId,
        package::Error,
    },
    sema::{
        compiler_items::{for_roles, resumable},
        model::Declarations,
    },
    support::{crates::generics::source::ResumableKind, hash::HashMap, retained::Growth},
    types::{
        GenericArgs, ItemId, Kind, Store, TypeId,
        arguments::Argument,
        callable::Convention,
        parameters::{
            clauses::Clause,
            predicates::{Bound, Predicate},
        },
        traits::ApplicationId,
    },
};

#[derive(Default)]
pub(super) struct Imported {
    pending: Vec<ImportedHeader>,
    pub(super) bodies: HashMap<DefId, ResumableBody>,
}

pub(in crate::sema) struct ImportedHeader {
    pub owner: DefId,
    pub origin: BodyOrigin,
    pub constructor: TypeId,
    pub signature: TypeId,
    pub kind: ResumableKind,
}

impl Declarations {
    pub(in crate::sema) fn imported_resumable_growth(&self) -> Growth {
        let registry = self.nested_outputs.as_deref();
        let imported = registry.and_then(|registry| registry.imported_resumables.as_deref());
        let (length, capacity) =
            imported.map_or((0, 0), |rows| (rows.pending.len(), rows.pending.capacity()));
        let mut growth = Growth::vector::<ImportedHeader>(length, capacity, 1);
        growth.bytes = growth
            .bytes
            .saturating_add(usize::from(registry.is_none()) * size_of::<Registry>())
            .saturating_add(usize::from(imported.is_none()) * size_of::<Imported>());
        growth
    }

    pub(in crate::sema) fn retain_imported_resumable(
        &mut self,
        header: ImportedHeader,
    ) -> Result<(), &'static str> {
        let growth = self.imported_resumable_growth();
        let registry = self.nested_outputs.get_or_insert_with(Box::default);
        registry.charge(growth.bytes)?;
        registry
            .imported_resumables
            .get_or_insert_with(Box::default)
            .pending
            .push(header);
        Ok(())
    }

    pub(in crate::sema) fn complete_imported_resumables(
        &mut self,
        report: &Report,
    ) -> Result<(), Error> {
        let Some(imported) = self
            .nested_outputs
            .as_deref_mut()
            .and_then(|registry| registry.imported_resumables.as_deref_mut())
        else {
            return Ok(());
        };
        let pending = std::mem::take(&mut imported.pending);
        let growth = Growth::map::<DefId, ResumableBody>(
            imported.bodies.len(),
            imported.bodies.capacity(),
            pending.len(),
        );
        self.charge_caller_inputs(growth.work, growth.bytes)
            .map_err(Error::unlocated)?;
        for header in pending {
            let body = header.complete(report, self)?;
            let registry = self.nested_outputs.get_or_insert_with(Box::default);
            let imported = registry
                .imported_resumables
                .get_or_insert_with(Box::default);
            let std::collections::hash_map::Entry::Vacant(slot) = imported.bodies.entry(body.owner)
            else {
                return Err(report.body_error(body.origin, "duplicate imported resumable body"));
            };
            slot.insert(body);
        }
        Ok(())
    }
}

impl ImportedHeader {
    fn complete(&self, report: &Report, facts: &Declarations) -> Result<ResumableBody, Error> {
        let error = |message| report.body_error(self.origin, message);
        let types = &facts.types;
        let (captures, result) = signature(types, self.constructor).map_err(error)?;
        let (parameters, returned) = signature(types, self.signature).map_err(error)?;
        let initial = parameters
            .strip_prefix(captures)
            .ok_or_else(|| error("imported resumable constructor changed its capture formals"))?;
        let [main, item, completion] = self.bounds(facts, result).map_err(error)? else {
            return Err(error(
                "imported resumable body requires the complete result contract",
            ));
        };
        let (item, protocol) = match self.kind {
            ResumableKind::Iterator => {
                let output = for_roles::generator_output(report, facts, self.origin.into())?;
                let (iterator, args) =
                    trait_bound(types, *main, result, output.iterator).map_err(error)?;
                let (_, fused) =
                    trait_bound(types, *completion, result, output.fused).map_err(error)?;
                if !initial.is_empty()
                    || returned != TypeId::UNIT
                    || args != GenericArgs::EMPTY
                    || fused != GenericArgs::EMPTY
                {
                    return Err(error(
                        "imported iterator changed its unit or marker contract",
                    ));
                }
                (
                    projection(types, *item, result, output.item, iterator).map_err(error)?,
                    GeneratorProtocol::Iterator(output),
                )
            }
            ResumableKind::Coroutine => {
                let output = resumable::coroutine_output(report, facts, self.origin.into())?;
                let (coroutine, args) =
                    trait_bound(types, *main, result, output.trait_).map_err(error)?;
                let resume = resume_type(types, args, initial).map_err(error)?;
                if projection(types, *completion, result, output.return_member, coroutine)
                    .map_err(error)?
                    != returned
                {
                    return Err(error("imported coroutine changed its actual returned type"));
                }
                (
                    projection(types, *item, result, output.yield_member, coroutine)
                        .map_err(error)?,
                    GeneratorProtocol::Coroutine {
                        output,
                        resume,
                        returned,
                    },
                )
            }
        };
        Ok(ResumableBody {
            owner: self.owner,
            origin: self.origin,
            result,
            item,
            signature: self.signature,
            protocol,
            initial_parameter: !initial.is_empty(),
        })
    }

    fn bounds<'a>(
        &self,
        facts: &'a Declarations,
        result: TypeId,
    ) -> Result<&'a [Clause], &'static str> {
        let Some(Kind::Opaque(id, GenericArgs::EMPTY)) = facts.types.kind(result) else {
            return Err("imported resumable constructor requires its actual closed opaque result");
        };
        let catalog = facts
            .crates
            .as_deref()
            .and_then(crate::sema::crates::Linkage::origin_catalog)
            .ok_or("imported resumable original lost its actual catalog")?;
        catalog.validate_function_body(self.owner, self.origin, self.kind.body_kind())?;
        let actual = DeclarationOrigin::Imported(catalog.declaration(self.owner)?);
        let declaration = facts
            .opaques
            .declarations
            .get(&id)
            .filter(|declaration| {
                declaration.owner == self.owner
                    && declaration.origin == actual
                    && declaration.application == result
                    && declaration.free_regions.is_empty()
                    && declaration.hidden.is_none()
            })
            .ok_or("imported resumable constructor changed its actual opaque declaration")?;
        declaration.require_current(facts, id)?;
        Ok(&declaration.bounds)
    }
}

fn signature(types: &Store, signature: TypeId) -> Result<(&[TypeId], TypeId), &'static str> {
    let Some(Kind::Function {
        parameters,
        result,
        bound_regions: 0,
        unsafe_: false,
        convention: Convention::RUST,
    }) = types.kind(signature)
    else {
        return Err("imported resumption requires its actual closed safe Rust signature");
    };
    let inputs = types
        .list(parameters)
        .ok_or("imported resumption lost its actual signature parameters")?;
    Ok((inputs, result))
}

fn trait_bound(
    types: &Store,
    clause: Clause,
    subject: TypeId,
    owner: DefId,
) -> Result<(ApplicationId, GenericArgs), &'static str> {
    let Clause::Predicate(Predicate {
        ty,
        bound: Bound::Trait(application),
    }) = clause
    else {
        return Err("imported resumable result requires its actual ordinary trait bound");
    };
    let trait_ = types
        .trait_application(application)
        .filter(|trait_| ty == subject && trait_.item == ItemId(owner.0))
        .ok_or("imported resumable result changed its actual trait identity")?;
    Ok((application, trait_.arguments))
}

fn projection(
    types: &Store,
    clause: Clause,
    subject: TypeId,
    owner: DefId,
    application: ApplicationId,
) -> Result<TypeId, &'static str> {
    let Clause::Predicate(Predicate {
        ty,
        bound: Bound::ProjectionEqual(result),
    }) = clause
    else {
        return Err("imported resumable result omitted its actual associated equality");
    };
    if !matches!(types.kind(ty), Some(Kind::Projection(actual))
        if actual.item == ItemId(owner.0)
            && actual.subject == subject
            && actual.trait_application == application
            && actual.arguments == GenericArgs::EMPTY)
    {
        return Err("imported resumable result changed its actual associated type identity");
    }
    Ok(result)
}

fn resume_type(
    types: &Store,
    args: GenericArgs,
    initial: &[TypeId],
) -> Result<TypeId, &'static str> {
    let mut args = types
        .arguments(args)
        .ok_or("imported coroutine lost its actual argument")?;
    let (Some(Argument::Type(resume)), None) = (args.next(), args.next()) else {
        return Err("imported coroutine requires one actual resume type");
    };
    if initial != [resume] && !(initial.is_empty() && resume == TypeId::UNIT) {
        return Err("imported coroutine changed its initial resume formal");
    }
    Ok(resume)
}
