//! Selected async method data cannot stand in for an authored or generated body.
use super::{CallTrait, Declarations, DefId, GenericArgs, ItemId, Kind, LangItem, Selected, role};
use crate::{
    support::constness::Constness,
    types::{
        RegionId, TypeId,
        arguments::Argument,
        callable::Convention,
        infer::{Context, Instantiation},
        instance::Instance,
        parameters::predicates::{Bound, Predicate},
        substitute,
    },
};

impl Selected {
    pub(in crate::sema) fn retain_method(
        &self,
        facts: &mut Declarations,
        instance: Instance,
        caller: Predicate,
        context: &mut Context,
    ) -> Result<Instance, &'static str> {
        let future = self.method_in_caller(facts, instance, caller, context)?;
        crate::sema::lending_methods::retain(facts, instance, future)
    }

    fn method_in_caller(
        &self,
        facts: &mut Declarations,
        instance: Instance,
        caller: Predicate,
        context: &mut Context,
    ) -> Result<crate::types::TypeId, &'static str> {
        let Some((application, Constness::Ordinary)) = caller.bound.trait_parts() else {
            return Err("async method lost its checked ordinary call premise");
        };
        if !self.authored_closure(facts)
            || (self.subject, self.application) == (caller.ty, application)
        {
            return self.require_method_with(
                facts,
                instance,
                self.authored_closure(facts).then_some(context),
            );
        }
        // The selected solver can open closure storage in fresh regions.
        // Relate its complete inputs back to the caller, so a selected
        // method stays in the exact signature namespace of the original call.
        let mut fold = Instantiation::new(context, &facts.types, &[])
            .map_err(|_| "async method could not open its caller inputs")?;
        let caller_goal = context
            .instantiate_predicate(&mut facts.types, caller, &mut fold)
            .map_err(|_| "async method could not instantiate its caller premise")?;
        context
            .equate_trait_predicate(
                &mut facts.types,
                &caller_goal,
                Predicate {
                    ty: self.subject,
                    bound: Bound::Trait(self.application),
                },
            )
            .map_err(|_| "async method inputs differ from the selected callable proof")?;
        Self {
            subject: caller.ty,
            application,
            future: self.future,
            output: self.output,
        }
        .require_method_with(facts, instance, Some(context))
    }

    pub(in crate::sema) fn require_method(
        &self,
        facts: &mut Declarations,
        instance: Instance,
    ) -> Result<crate::types::TypeId, &'static str> {
        self.require_method_with(facts, instance, None)
    }

    fn require_method_with(
        &self,
        facts: &mut Declarations,
        instance: Instance,
        context: Option<&mut Context>,
    ) -> Result<crate::types::TypeId, &'static str> {
        let parent = facts
            .types
            .trait_application(self.application)
            .ok_or("missing async method parent")?;
        let original = self.require_application(facts, instance, DefId(parent.item.0))?;
        let kind =
            super::kind(facts, parent.item)?.ok_or("async method has a different actual trait")?;
        let Some(Kind::FunctionItem {
            item, signature, ..
        }) = facts.types.kind(instance.ty())
        else {
            return Err("async method requires its actual full function item");
        };
        let method = DefId(item.0);
        let header = facts
            .function_header(method)?
            .ok_or("async method has no actual header")?;
        if facts.associated.trait_owner(method) != Some(DefId(parent.item.0))
            || header.declaration.source().is_none()
            || header.body.is_some()
        {
            return Err("automatic async method requires its actual required source declaration");
        }
        let Some(Kind::Function {
            bound_regions,
            parameters,
            result,
            unsafe_: false,
            convention: Convention::RUST_CALL,
        }) = facts.types.kind(signature)
        else {
            return Err("async method requires its actual safe rust-call signature");
        };
        let [receiver, tuple] = facts
            .types
            .list(parameters)
            .ok_or("missing async method parameters")?
        else {
            return Err("async method requires receiver and tuple arguments");
        };
        let (receiver, tuple) = (*receiver, *tuple);
        let Some(Kind::Function {
            bound_regions: expected_binders,
            parameters: expected_parameters,
            result: expected_result,
            unsafe_: false,
            convention: Convention::RUST_CALL,
        }) = facts.types.kind(original)
        else {
            return Err("async method lost its actual canonical signature");
        };
        if bound_regions != expected_binders || parameters != expected_parameters {
            return Err("async method changed its canonical parameter substitution");
        }
        let inputs = MethodInputs::inside(facts, kind, self.subject, parent.arguments)?;
        if tuple != inputs.tuple || !inputs.accepts_receiver(facts, receiver, bound_regions) {
            return Err("async method changed its selected receiver or tuple input");
        }
        let family = if self.authored_closure(facts) {
            facts.open_lending_result(inputs.subject, tuple, inputs.receiver)?
        } else {
            self.future
        };
        inputs.check_result(facts, expected_result, family, None)?;
        inputs.check_result(facts, result, family, context)?;
        Ok(family)
    }

    fn require_application(
        &self,
        facts: &mut Declarations,
        instance: Instance,
        parent: DefId,
    ) -> Result<crate::types::TypeId, &'static str> {
        let template = *facts
            .generics
            .trait_self_bounds
            .get(&parent)
            .ok_or("async callable method lost its actual declared Self bound")?;
        let payments =
            crate::sema::header_attributes::source_payments(facts.must_use_contracts.as_deref())
                .map_err(|_| "async callable method lost its actual source payer")?;
        let mut fold =
            crate::sema::dispatch::callable_substitution_paid(facts, instance, &|work, bytes| {
                payments.charge(work, bytes)
            })?;
        let goal = fold.predicate_charged(&mut facts.types, template, &|work, bytes| {
            payments.charge(work, bytes)
        })?;
        if goal.ty != self.subject
            || goal.bound.trait_parts() != Some((self.application, Constness::Ordinary))
        {
            return Err("async method differs from its selected full callable application");
        }
        let Some(Kind::FunctionItem { item, .. }) = facts.types.kind(instance.ty()) else {
            return Err("async method lost its canonical function identity");
        };
        let signature = facts
            .lifetimes
            .callables
            .get(item)
            .ok_or("async method lost its canonical callable template")?
            .signature;
        if facts
            .function_header(DefId(item.0))?
            .is_none_or(|header| header.signature != signature)
        {
            return Err("async method changed its actual canonical declaration signature");
        }
        let signature = fold.apply_argument_charged(
            &mut facts.types,
            Argument::Type(signature),
            &|work, bytes| payments.charge(work, bytes),
        )?;
        let Argument::Type(signature) = signature else {
            return Err("async method canonical substitution changed its argument kind");
        };
        Ok(signature)
    }
}

struct MethodInputs {
    kind: CallTrait,
    subject: TypeId,
    tuple: TypeId,
    arguments: GenericArgs,
    receiver: Option<RegionId>,
}

impl MethodInputs {
    fn inside(
        facts: &mut Declarations,
        kind: CallTrait,
        subject: TypeId,
        arguments: GenericArgs,
    ) -> Result<Self, &'static str> {
        let mut params = facts
            .types
            .arguments(arguments)
            .ok_or("missing async method arguments")?;
        let (Some(Argument::Type(tuple)), None) = (params.next(), params.next()) else {
            return Err("authored async method requires one actual tuple input");
        };
        if kind == CallTrait::FnOnce {
            return Ok(Self {
                kind,
                subject,
                tuple,
                arguments,
                receiver: None,
            });
        }
        // The trait application is outside the method's late receiver binder.
        // Its stored Self and tuple move under that binder as complete inputs.
        let (types, payments) = facts.caller_input_store()?;
        let pay = |work, bytes| payments.charge(work, bytes);
        let mut lift = substitute::Bound::shift(1);
        let subject = lift.apply_charged(types, subject, &pay)?;
        let inside_tuple = lift.apply_charged(types, tuple, &pay)?;
        let arguments = if inside_tuple == tuple {
            arguments
        } else {
            types.intern_arguments_observed::<true>(&[Argument::Type(inside_tuple)], &pay)?
        };
        Ok(Self {
            kind,
            subject,
            tuple: inside_tuple,
            arguments,
            receiver: Some(RegionId::bound(0, 0)?),
        })
    }

    fn accepts_receiver(&self, facts: &Declarations, actual: TypeId, bound_regions: u32) -> bool {
        match self.receiver {
            None => bound_regions == 0 && actual == self.subject,
            Some(expected) => {
                bound_regions == 1
                    && matches!(facts.types.kind(actual), Some(Kind::Reference { referent, mutable, region })
                    if referent == self.subject && mutable == (self.kind == CallTrait::FnMut)
                        && region == expected)
            }
        }
    }

    fn check_result(
        &self,
        facts: &mut Declarations,
        result: TypeId,
        future: TypeId,
        context: Option<&mut Context>,
    ) -> Result<(), &'static str> {
        if result == future {
            return Ok(());
        }
        let Some(Kind::Projection(application)) = facts.types.kind(result) else {
            return Err("async method result differs from its selected returned future");
        };
        let (owner, member) = if self.kind == CallTrait::FnOnce {
            (LangItem::AsyncFnOnce, LangItem::CallOnceFuture)
        } else {
            (LangItem::AsyncFnMut, LangItem::CallRefFuture)
        };
        let owner = role(facts, owner)?;
        let member = role(facts, member)?;
        let parent = facts
            .types
            .trait_application(application.trait_application)
            .ok_or("missing async result parent")?;
        let mut family = facts
            .types
            .arguments(application.arguments)
            .ok_or("missing async result family")?;
        let valid_family = if self.kind == CallTrait::FnOnce {
            family.len() == 0
        } else {
            family.len() == 1
                && matches!(family.next(), Some(Argument::Lifetime(region)) if region.bound_parts() == Some((0, 0)))
        };
        if application.item != ItemId(member.0)
            || parent.item != ItemId(owner.0)
            || parent.arguments != self.arguments
            || !valid_family
        {
            return Err("async method changed its actual returned future family");
        }
        if application.subject == self.subject {
            return Ok(());
        }
        let context = context.ok_or("async method changed its canonical returned future Self")?;
        // Normalizing a concrete call item may open the projection's closure
        // input independently of the receiver. Relate those inputs below the
        // actual method binder before replacing the projection in its signature.
        let bound = Bound::Trait(application.trait_application);
        let mut fold = Instantiation::new(context, &facts.types, &[])
            .map_err(|_| "async result could not open its selected projection inputs")?;
        let got = context
            .instantiate_predicate(
                &mut facts.types,
                Predicate {
                    ty: application.subject,
                    bound,
                },
                &mut fold,
            )
            .map_err(|_| "async result could not instantiate its selected projection inputs")?;
        let ambient: &[u32] = if self.kind == CallTrait::FnOnce {
            &[]
        } else {
            &[1]
        };
        context
            .equate_trait_predicate_inside(
                &mut facts.types,
                &got,
                Predicate {
                    ty: self.subject,
                    bound,
                },
                ambient,
            )
            .map_err(|_| "async result projection Self differs from its checked receiver")
    }
}
