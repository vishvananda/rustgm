//! A generator's required iteration method uses its authored result guarantee.
mod resume_protocol;
use super::{Declarations, Dispatcher, Failure, Preparation, selection};
use crate::sema::nested_outputs::{GeneratorProtocol, ResumableBody};
use crate::{
    resolve::model::DefId,
    types::{
        GenericArgs, Kind, TypeId,
        arguments::Argument,
        callable::Convention,
        instance::Instance,
        parameters::predicates::{Bound, Predicate},
    },
};
#[cfg(test)]
#[path = "../../../tests/invariants/generator_next.rs"]
mod tests;

/// The actual required method, specialized to the checked generator.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Method {
    instance: Instance,
    generator: TypeId,
}
impl Method {
    pub(crate) const fn instance(self) -> Instance {
        self.instance
    }
    pub(crate) const fn generator(self) -> TypeId {
        self.generator
    }
}

pub(super) fn target(
    facts: &mut Declarations,
    context: &mut crate::types::infer::Context,
    callable: TypeId,
    method: DefId,
    predicate: Predicate,
) -> Result<Option<TypeId>, Failure> {
    let mut ty = predicate.ty;
    loop {
        if facts.generated_resumable(ty).is_some() {
            let block = facts.resumable_application(ty)?;
            return Ok(applies(facts, callable, method, predicate, &block)?.then_some(ty));
        }
        let Some(Kind::Opaque(id, arguments)) = facts.types.kind(ty) else {
            return Ok(None);
        };
        let Some(declaration) = facts.opaques.declarations.get(&id) else {
            return Ok(None);
        };
        let Some(hidden) = declaration.hidden else {
            return Ok(None);
        };
        if declaration.application == ty {
            context.account_work(1).map_err(|error| error.to_string())?;
            ty = hidden;
            continue;
        }
        let mut fold = declaration.substitution(&facts.types, arguments)?;
        ty = fold.apply(&mut facts.types, hidden)?;
        context
            .account_work(fold.steps.saturating_add(1))
            .map_err(|error| error.to_string())?;
    }
}

fn applies(
    facts: &Declarations,
    callable: TypeId,
    method: DefId,
    predicate: Predicate,
    block: &ResumableBody,
) -> Result<bool, &'static str> {
    let GeneratorProtocol::Iterator(iteration) = block.protocol else {
        return resume_protocol::applies(facts, callable, method, predicate, block);
    };
    if iteration.next != method {
        return Ok(false);
    }
    let types = &facts.types;
    let Bound::Trait(trait_) = predicate.bound else {
        return Err("generator iteration requires its ordinary source trait");
    };
    if types.trait_application(trait_).is_none_or(|actual| {
        actual.item.0 != iteration.iterator.0 || actual.arguments != GenericArgs::EMPTY
    }) {
        return Err("generator iteration changed its actual Iterator application");
    }
    let Some(Kind::FunctionItem { signature, .. }) = types.kind(callable) else {
        return Err("generator iteration requires its actual required method");
    };
    let Some(Kind::Function {
        parameters,
        result,
        unsafe_: false,
        convention: Convention::RUST,
        bound_regions: 1,
    }) = types.kind(signature)
    else {
        return Err("generator next changed its actual Rust signature");
    };
    let Some([receiver]) = types.list(parameters) else {
        return Err("generator next requires its actual receiver");
    };
    if !matches!(types.kind(*receiver), Some(Kind::Reference { mutable: true, referent, region })
        if referent == predicate.ty && region.bound_parts() == Some((0, 0)))
    {
        return Err("generator next changed its actual mutable Self input");
    }
    let Some(Kind::Adt(option, arguments)) = types.kind(result) else {
        return Err("generator next lost its actual Option result");
    };
    let mut arguments = types
        .arguments(arguments)
        .ok_or("generator next lost its actual item argument")?;
    let (Some(Argument::Type(item)), None) = (arguments.next(), arguments.next()) else {
        return Err("generator next requires its single actual item argument");
    };
    let item_matches = item == block.item
        || matches!(types.kind(item), Some(Kind::Projection(application))
            if application.item.0 == iteration.item.0
                && application.subject == predicate.ty
                && application.trait_application == trait_
                && application.arguments == GenericArgs::EMPTY);
    if option != iteration.option || !item_matches {
        return Err("generator next changed its actual Option or Iterator::Item");
    }
    Ok(true)
}

impl Dispatcher {
    pub(super) fn select_generated_resumption(
        &mut self,
        facts: &mut Declarations,
        callable: TypeId,
        predicate: Predicate,
        generator: TypeId,
        preparation: Option<&mut dyn Preparation>,
    ) -> Result<TypeId, Failure> {
        let goal = Predicate {
            ty: generator,
            ..predicate
        };
        let evidence = self.source_evidence(facts, goal, preparation)?;
        if !matches!(evidence.source, selection::Source::ResultBound(actual) if actual == goal) {
            return Err("generator next requires its actual generated result guarantee".into());
        }
        self.extend_evidence(evidence.proof)?;
        let instance = Instance::new(&facts.types, callable)?;
        crate::sema::primitive_methods::retain_generator(
            facts,
            Method {
                instance,
                generator,
            },
        )?;
        self.selected.insert(callable, callable);
        Ok(callable)
    }
}
