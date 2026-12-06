//! Owned immutable bodies let demand discovery append proofs without revisiting earlier CFGs.
mod bridges;
pub(crate) use bridges::{Bridge, Forwarding};
mod completed_scope;
mod scheduled;
pub(crate) use scheduled::FutureCaller;
mod cstage;
mod loaned;
pub(crate) use cstage::{Completed, ConstInitial, with_const_original};
mod parents;
use super::{Checked, Environment, Error};
use crate::{
    body::{
        drops,
        ir::{Body, Owner, Program},
    },
    borrow::{
        destruction::{self, glue},
        regions, templates,
    },
    types::Kind,
};
pub(crate) use completed_scope::{CompleteGroup, PairedProved, ParentMember};
pub(crate) use parents::{OwnedParent, PaidInline, ScopeOwner};
use std::hash::BuildHasher;

pub(crate) struct Proved {
    body: Body,
    /// Boxed: most bodies retain no runtime cleanup plan.
    plan: Option<Box<destruction::Plan>>,
    destruction: bool,
    callable_targets: Option<Box<crate::types::substitute::Bound>>,
}
pub(crate) struct NativeCaller<'a> {
    pub(crate) is_constructor: &'a dyn Fn(crate::types::ItemId) -> bool,
    pub(crate) proof: &'a regions::Body,
}

impl Proved {
    pub(crate) fn resolve_callables(
        &mut self,
        types: &mut crate::types::Store,
        caller: Option<NativeCaller<'_>>,
    ) -> Result<(), &'static str> {
        let mut statics = self.callable_targets.take();
        let mut constructor_fold = None;
        let mut captured_calls = None;
        if let Some(caller) = &caller {
            constructor_fold = super::static_targets::prepare_constructors(
                types,
                &self.body,
                caller.is_constructor,
                caller.proof,
            )?;
            captured_calls =
                super::static_targets::prepare_captured_calls(types, &self.body, caller.proof)?;
        }
        let constructors = caller
            .map(|caller| caller.is_constructor)
            .zip(constructor_fold.as_deref_mut());
        if statics.is_some() || constructors.is_some() || captured_calls.is_some() {
            let folds = super::static_targets::Folds {
                statics: statics.as_deref_mut(),
                constructors,
                captured_calls: captured_calls.as_deref_mut(),
            };
            super::static_targets::resolve(types, &mut self.body, folds)?;
        }
        Ok(())
    }
    pub(crate) const fn body(&self) -> &Body {
        &self.body
    }
    pub(crate) fn plan(&self) -> Option<&destruction::Plan> {
        self.plan.as_deref()
    }
}

pub(crate) struct Verifier {
    reused: super::Reused,
    drops: Option<crate::types::destruction::regions::Regions>,
    /// Substitution-invariant facts shared by instances of one template.
    structures: super::structure::Cache,
    const_owner: Option<std::sync::Arc<()>>,
}
#[derive(Clone, Copy)]
enum Original<'a> {
    Ordinary,
    Factory(&'a crate::body::factories::Permit),
    Adapter(&'a Proved, &'a crate::body::adapters::Template),
}
impl Original<'_> {
    fn validate_source(&self, types: &crate::types::Store, body: &Body) -> Result<(), Error> {
        let error = |message: &str| Error {
            moved: None,
            node: Some(body.source.into()),
            message: message.into(),
        };
        if let Self::Factory(factory) = self
            && let Some(future) = factory.future()
        {
            future.require_current(types, body).map_err(error)?;
        } else if let Self::Factory(factory) = self
            && let Some(generator) = factory.generator()
        {
            generator.require_current(types, body).map_err(error)?;
        } else {
            crate::body::coroutines::require_ordinary_body(body).map_err(error)?;
        }
        let adapter_source = match self {
            Original::Ordinary | Original::Factory(_) => None,
            Original::Adapter(source, template) => Some((source, template)),
        };
        match (body.owner, adapter_source) {
            (Owner::ClosureAdapter { .. }, Some((source, template))) => {
                template
                    .validate(types, source.body(), body)
                    .map_err(error)?;
            }
            (Owner::ClosureAdapter { .. }, None) => {
                return Err(error(
                    "receiver adapter requires its checked original source proof",
                ));
            }
            (_, Some(_)) => {
                return Err(error(
                    "adapter source proof cannot authorize an ordinary owner",
                ));
            }
            (_, None) => {}
        }
        Ok(())
    }
    fn validate_instance(
        &self,
        types: &crate::types::Store,
        templates: &templates::Checked<'_>,
        body: &Body,
    ) -> Result<(), Error> {
        let error = |message: &str| Error {
            moved: None,
            node: Some(body.source.into()),
            message: message.into(),
        };
        if let Self::Factory(factory) = self {
            if factory.instance() != body.instance {
                return Err(error(
                    "factory proof belongs to a different selected instance",
                ));
            }
            if let Some(future) = factory.future() {
                future_family(types, templates, body, future).map_err(error)?;
                if body.instance.is_none() {
                    if future.entry().is_none() {
                        return Err(error(
                            "factory without Instance requires its genuine generated entry",
                        ));
                    }
                    return Ok(());
                }
                if future
                    .entry()
                    .is_some_and(|key| key.operation == crate::types::future::Operation::Poll)
                {
                    return Ok(());
                }
            } else if body.instance.is_none() {
                return Err(error("factory proof requires its exact selected instance"));
            }
        }
        if let Some(instance) = body.instance {
            let selected = match (body.owner, types.kind(instance.ty())) {
                (Owner::ClosureAdapter { adapter, .. }, Some(Kind::Closure { .. })) => {
                    adapter.instance() == instance && matches!(self, Self::Adapter(..))
                }
                (
                    Owner::Function {
                        definition,
                        signature,
                        ..
                    },
                    Some(Kind::FunctionItem {
                        item,
                        signature: actual,
                        ..
                    }),
                ) => definition.0 == item.0 && signature == actual,
                (
                    Owner::Closure {
                        identity,
                        signature,
                        ..
                    },
                    Some(Kind::Closure {
                        identity: actual,
                        signature: selected,
                        ..
                    }),
                ) => identity == actual && signature == selected,
                _ => false,
            };
            if !selected || types.contains_parameters(instance.ty()) != Some(false) {
                return Err(error(
                    "instance proof has a different owner or unresolved parameters",
                ));
            }
            if let Self::Factory(factory) = self {
                if factory.instance() != Some(instance) {
                    return Err(error(
                        "factory proof belongs to a different selected instance",
                    ));
                }
            } else if !matches!(self, Self::Adapter(..)) && templates.contract(body).is_none() {
                return Err(error("instance has no checked original template"));
            }
        }
        Ok(())
    }
}

fn future_family(
    types: &crate::types::Store,
    templates: &templates::Checked<'_>,
    body: &Body,
    future: &crate::body::coroutines::Permit,
) -> Result<(), &'static str> {
    future.require_current(types, body)?;
    let identity = future.family(types)?;
    templates.future_store(types)?;
    let (template, input, regions) = templates
        .async_body(identity)
        .ok_or("future operation lacks its actual checked deferred family")?;
    let Some((formal, _, _, _)) = types.authored_future_template(identity)? else {
        return Err("future permit lost its actual defining capture frame");
    };
    let Some(Kind::Opaque(actual, captures)) = types.kind(formal) else {
        return Err("future permit lost its formal opaque application");
    };
    if actual != identity
        || template.body.source != future.source().into()
        || input.key != template.body.key()
        || regions.key != input.key
        || regions.source != template.body.source
        || !matches!(template.body.owner, Owner::AsyncBody { identity:actual, future:selected, .. }
            if actual == identity && types.kind(selected) == Some(Kind::Future { identity, arguments: captures }))
    {
        return Err("future permit changed its actual checked source family");
    }
    future.require_original(&template.body, body)?;
    Ok(())
}
impl Verifier {
    pub(crate) fn new(methods: Option<&[drops::Method]>) -> Result<Self, &'static str> {
        Ok(Self {
            reused: super::Reused::default(),
            structures: super::structure::Cache::default(),
            const_owner: None,
            drops: methods
                .map(|methods| {
                    crate::types::destruction::regions::Regions::new(methods.iter().map(|m| m.item))
                })
                .transpose()?,
        })
    }
    pub(crate) fn prove<S: BuildHasher>(
        &mut self,
        environment: &mut Environment<'_, S>,
        templates: &templates::Checked<'_>,
        contract: &regions::Body,
        body: Body,
        catalog: Option<&mut glue::Catalog<'_>>,
        factory: Option<&crate::body::factories::Permit>,
    ) -> Result<Proved, Error> {
        self.prove_inner(
            environment,
            templates,
            contract,
            body,
            catalog,
            factory.map_or(Original::Ordinary, Original::Factory),
        )
    }
    pub(crate) fn prove_adapter<S: BuildHasher>(
        &mut self,
        environment: &mut Environment<'_, S>,
        templates: &templates::Checked<'_>,
        contract: &regions::Body,
        body: Body,
        catalog: Option<&mut glue::Catalog<'_>>,
        source: (&Proved, &crate::body::adapters::Template),
    ) -> Result<Proved, Error> {
        self.prove_inner(
            environment,
            templates,
            contract,
            body,
            catalog,
            Original::Adapter(source.0, source.1),
        )
    }
    fn prove_inner<S: BuildHasher>(
        &mut self,
        environment: &mut Environment<'_, S>,
        templates: &templates::Checked<'_>,
        contract: &regions::Body,
        body: Body,
        catalog: Option<&mut glue::Catalog<'_>>,
        original: Original<'_>,
    ) -> Result<Proved, Error> {
        let error = |message: &str| Error {
            moved: None,
            node: Some(body.source.into()),
            message: message.into(),
        };
        original.validate_source(environment.types, &body)?;
        super::require_body_promotions(&body)?;
        if contract.key != body.key()
            || contract.source != body.source
            || contract.instance != body.instance
        {
            return Err(error("instance proof belongs to another body"));
        }
        original.validate_instance(environment.types, templates, &body)?;
        // A validated ordinary instance clones its checked template's CFG.
        let family = (body.instance.is_some() && matches!(original, Original::Ordinary))
            .then(|| super::structure::promoted(&body));
        let found = match &family {
            Some(promoted) => self.structures.find(&body, promoted)?,
            None => super::structure::Found::First,
        };
        let mut proved = None;
        let structure = match found {
            super::structure::Found::Shared(shared) => super::structure::Use::Shared(shared),
            super::structure::Found::Keep => super::structure::Use::Keep(&mut proved),
            super::structure::Found::First => super::structure::Use::Own,
        };
        let future = match original {
            Original::Factory(permit) => permit.future(),
            _ => None,
        };
        let plan = match (&mut self.drops, catalog) {
            (Some(drops), Some(catalog)) => super::prove_cleanup_using(
                environment,
                &mut self.reused,
                drops,
                &body,
                contract,
                catalog,
                (structure, future),
            )?,
            (None, None) => {
                super::prove_body_using::<false, _>(
                    environment,
                    &mut self.reused,
                    &body,
                    contract,
                    (structure, future),
                )?;
                None
            }
            _ => {
                return Err(error(
                    "instance cleanup proof has a different destructor environment",
                ));
            }
        };
        if let (Some(promoted), Some(proved)) = (family, proved) {
            self.structures.insert(&body, promoted, proved);
        }
        Ok(Proved {
            callable_targets: super::static_targets::prepare(contract).map_err(error)?,
            body,
            plan: plan.map(Box::new),
            destruction: self.drops.is_some(),
        })
    }
}

/// Immutable proved bodies in their final order with their selected cleanup.
/// Inspection borrows the existing executable token; lowering may consume the
/// bodies once, in demand order, releasing each after its emission.
pub(crate) struct Assembled {
    program: Program,
    destruction: Option<Box<destruction::Proof>>,
    forwarding: Forwarding,
}
#[cfg(test)]
const _: [(); size_of::<Program>()
    + size_of::<Option<Box<destruction::Proof>>>()
    + size_of::<Forwarding>()] = [(); size_of::<Assembled>()];
impl Assembled {
    /// Lend the existing executable token. No caller can mutate the owned
    /// bodies between proof and use.
    pub(crate) fn with_checked<T>(self, use_checked: impl FnOnce(&Checked<'_>) -> T) -> T {
        use_checked(&Checked {
            program: &self.program,
            destruction: self.destruction,
            forwarding: Some(&self.forwarding),
        })
    }
    #[cfg(test)]
    pub(crate) const fn program(&self) -> &Program {
        &self.program
    }
    /// Hand the proved bodies and cleanup proof to executable lowering, which
    /// consumes each body once and never mutates it.
    pub(crate) fn into_lowering(self) -> (Program, Option<Box<destruction::Proof>>, Forwarding) {
        (self.program, self.destruction, self.forwarding)
    }
}

/// Consume immutable proved bodies in their final order.
pub(crate) fn assemble_forwarded(
    mut program: Program,
    bodies: Vec<Proved>,
    recipes: Option<glue::Recipes>,
    forwarding: Forwarding,
) -> Result<Assembled, Error> {
    let owned_cleanup = program.drops.is_some();
    if forwarding.keys().any(|&index| index >= bodies.len()) {
        return Err(Error {
            moved: None,
            node: None,
            message: "factory forwarding has no actual proved body index".into(),
        });
    }
    if !program.bodies.is_empty()
        || (owned_cleanup && recipes.is_none())
        || (!owned_cleanup
            && recipes
                .as_ref()
                .is_some_and(|recipes| !recipes.has_exposed()))
        || program
            .drops
            .as_ref()
            .is_some_and(|pending| pending.bodies.len() != bodies.len())
        || bodies.iter().any(|body| {
            body.destruction != owned_cleanup || (!owned_cleanup && body.plan.is_some())
        })
    {
        return Err(Error {
            moved: None,
            node: None,
            message: "instance assembly contains unproved bodies or inconsistent cleanup".into(),
        });
    }
    let mut plans = if owned_cleanup {
        Vec::with_capacity(bodies.len())
    } else {
        Vec::new()
    };
    program.bodies.reserve_exact(bodies.len());
    // Release the proved records progressively while their bodies move.
    let mut bodies = bodies;
    bodies.reverse();
    while let Some(proved) = bodies.pop() {
        program.bodies.push(proved.body);
        if owned_cleanup {
            plans.push(proved.plan);
        }
        if bodies.len() < bodies.capacity() / 2 {
            bodies.shrink_to_fit();
        }
    }
    let destruction = recipes.map(|recipes| Box::new(destruction::Proof { plans, recipes }));
    Ok(Assembled {
        program,
        destruction,
        forwarding,
    })
}
#[cfg(test)]
fn assemble(
    program: Program,
    bodies: Vec<Proved>,
    recipes: Option<glue::Recipes>,
) -> Result<Assembled, Error> {
    assemble_forwarded(program, bodies, recipes, Forwarding::default())
}

/// Consume immutable proved bodies in their final order, then lend the existing
/// executable token. No caller can mutate the owned bodies between proof and use.
#[cfg(test)]
pub(crate) fn with_checked<T>(
    program: Program,
    bodies: Vec<Proved>,
    recipes: Option<glue::Recipes>,
    use_checked: impl FnOnce(&Checked<'_>) -> T,
) -> Result<T, Error> {
    Ok(assemble(program, bodies, recipes)?.with_checked(use_checked))
}

#[cfg(test)]
#[path = "../../../tests/invariants/exposure_proofs.rs"]
mod exposure_proofs;
