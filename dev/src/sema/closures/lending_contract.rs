//! An authored closure's body Output and the call's future are different types.
use super::{Body, ClosureId};
use crate::{
    resolve::{expansion::Report, model::DefId, package::Error},
    sema::{
        compiler_items,
        model::{Declarations, Function},
    },
    types::{
        GenericArgs, ItemId, Kind, RegionId, Store, TypeId,
        arguments::Argument,
        callable::late_result,
        closure::CallKind,
        parameters::{ParameterId, argument_id},
        substitute::Bound,
    },
};

impl Declarations {
    /// Register the source Future and its reserved closure constructor.
    /// This authenticates typing, not a checked frame or executable body.
    pub(in crate::sema) fn declare_lending_result(
        &mut self,
        report: &Report,
        closure: Body,
    ) -> Result<Option<Function>, Error> {
        let Some(owner) = closure
            .deferred()
            .filter(|_| self.source_bindings.is_some())
        else {
            return Ok(None);
        };
        let error = |message| Self::error(report, closure.source, message);
        let execution = closure
            .execution
            .ok_or_else(|| error("authored async closure has no actual receiver contract"))?;
        let Some(Kind::Closure {
            identity,
            arguments,
            ..
        }) = self.types.kind(execution.self_ty)
        else {
            return Err(error("authored async closure lost its actual capture type"));
        };
        let actual = report
            .resolution
            .definitions
            .get(owner.0 as usize)
            .ok_or_else(|| error("authored async closure lost its actual deferred declaration"))?;
        if identity != closure.identity
            || actual.node != Some(closure.source)
            || !report
                .resolution
                .async_closure_owners(actual.scope)
                .is_some_and(|(deferred, by_move)| {
                    owner == deferred || owner == by_move && execution.receiver == CallKind::Once
                })
            || self.opaques.owners.contains_key(&owner)
        {
            return Err(error(
                "authored async closure changed its actual deferred declaration",
            ));
        }
        let Some(Kind::Function { result: output, .. }) = self.types.kind(closure.signature) else {
            return Err(error("authored async closure lost its checked body Output"));
        };
        let roles = compiler_items::resumable::signature_roles(report, self)?;
        let captures = self
            .lending_captures(arguments, execution.universals)
            .map_err(error)?;
        let application =
            self.bind_authored_future(report, closure.source, owner, captures, output, roles)?;
        self.register_lending_constructor(closure, owner, application, arguments)
            .map(Some)
            .map_err(error)
    }

    fn register_lending_constructor(
        &mut self,
        closure: Body,
        owner: DefId,
        future: TypeId,
        arguments: GenericArgs,
    ) -> Result<Function, &'static str> {
        let execution = closure
            .execution
            .ok_or("missing actual lending execution")?;
        let Some(Kind::Function {
            bound_regions,
            parameters,
            unsafe_,
            convention,
            ..
        }) = self.types.kind(execution.signature)
        else {
            return Err("missing actual lending execution signature");
        };
        let (types, payments) = self.caller_input_store()?;
        let pay = |work, bytes| payments.charge(work, bytes);
        let signature = types.intern_observed::<true>(
            Kind::Function {
                parameters,
                result: future,
                bound_regions,
                unsafe_,
                convention,
            },
            &pay,
        )?;
        let constructor = types.intern_observed::<true>(
            Kind::FunctionItem {
                item: ItemId(owner.0),
                signature,
                arguments,
            },
            &pay,
        )?;
        let scheme = super::super::lifetimes::FunctionRegions {
            total: execution.universals,
            ..super::super::lifetimes::FunctionRegions::empty()
        };
        let function = Function {
            definition: owner,
            node: closure.source,
            signature,
            parameters: closure.parameters,
            body: Some(closure.source),
        };
        if self.definitions[owner.0 as usize]
            .replace(constructor)
            .is_some()
            || self.lifetimes.functions.insert(owner, scheme).is_some()
            || self
                .function_indices
                .insert(owner, self.functions.len())
                .is_some()
        {
            return Err("lending constructor reused its reserved source declaration");
        }
        self.functions.push(function);
        Ok(function)
    }

    /// Authenticate the compiler-owned constructor through the actual closure row.
    pub(crate) fn lending_constructor(&self, function: &Function) -> Option<&Body> {
        let primary = self.closures.get(function.node)?;
        let closure = if primary.deferred() == Some(function.definition) {
            primary
        } else {
            self.closures.consuming_execution(primary.identity)?
        };
        (closure.deferred() == Some(function.definition)
            && function.body == Some(closure.source)
            && function.parameters.start == closure.parameters.start
            && function.parameters.end == closure.parameters.end)
            .then_some(closure)
    }

    /// Compiler-owned closure constructors have no independent source
    /// function attributes. Their actual authored closure identifies them.
    pub(crate) fn authored_lending_constructor(&self, definition: DefId) -> bool {
        self.typed_function_bodies.contains(&definition)
            && self
                .function_indices
                .get(&definition)
                .and_then(|&index| self.functions.get(index))
                .is_some_and(|function| {
                    function.definition == definition
                        && self.lending_constructor(function).is_some()
                })
    }

    /// A source closure row and its checked deferred CFG share one source
    /// key. Consumers of defining bodies must select only the latter.
    pub(crate) fn registered_lending_original(&self, closure: &Body) -> bool {
        closure
            .deferred()
            .and_then(|owner| self.function_indices.get(&owner))
            .and_then(|&index| self.functions.get(index))
            .and_then(|function| self.lending_constructor(function))
            .is_some_and(|body| body.identity == closure.identity)
    }

    fn lending_captures(
        &mut self,
        inherited: crate::types::GenericArgs,
        universals: u32,
    ) -> Result<crate::types::GenericArgs, &'static str> {
        let values = self
            .types
            .arguments(inherited)
            .ok_or("deferred closure lost inherited arguments")?;
        let count = (universals as usize).saturating_add(values.len());
        self.charge_caller_inputs(count, count.saturating_mul(size_of::<Argument>()))?;
        let mut captures = Vec::with_capacity(count);
        for ordinal in 0..universals {
            let slot = u16::try_from(ordinal)
                .map_err(|_| "lending receiver binder exceeds its slot encoding")?;
            captures.push(Argument::Lifetime(RegionId::bound(0, slot)?));
        }
        captures.extend(values.filter(|argument| !matches!(argument, Argument::Lifetime(_))));
        let (types, payments) = self.caller_input_store()?;
        types.intern_arguments_observed::<true>(&captures, &|work, bytes| {
            payments.charge(work, bytes)
        })
    }

    /// Open just the checked lifetime ports supplied by this selected application.
    /// In particular, the lending future's borrow comes from the GAT argument,
    /// not from an enclosing capture or the opaque's formal lifetime.
    pub(crate) fn open_lending_result(
        &mut self,
        subject: TypeId,
        tuple: TypeId,
        receiver: Option<RegionId>,
    ) -> Result<TypeId, &'static str> {
        let Some(Kind::Closure {
            identity,
            arguments,
            environment,
            ..
        }) = self.types.kind(subject)
        else {
            return Err("lending result requires its actual closure application");
        };
        let source = *self
            .closures
            .async_execution(identity, receiver.is_none())
            .ok_or("lending result lost its actual closure body")?;
        let execution = source
            .execution
            .ok_or("lending result lost its checked closure execution")?;
        let nominal = self
            .declared_call_future(identity, receiver.is_none())
            .ok_or("lending result lost its actual source Future")?;
        let (types, payments) = self.caller_input_store()?;
        let pay = |work, bytes| payments.charge(work, bytes);
        let LendingInputs { parameters, ports } =
            lending_inputs(types, execution, arguments, environment, tuple, &pay)?;
        let mut regions = late_result::input_regions(types, &ports, execution.universals, &pay)?
            .ok_or("lending result changed the checked capture or argument shape")?;
        bind_inherited(&mut regions, parameters.inherited, source.inherited)?;
        match (execution.receiver, receiver) {
            (CallKind::Once, None) => {}
            (CallKind::Once, Some(_)) => {
                return Err("owned async closure cannot lend its receiver");
            }
            (_, Some(region)) => {
                let slot = regions
                    .last_mut()
                    .ok_or("lending execution lost its receiver slot")?;
                if slot.replace(region).is_some() {
                    return Err("lending receiver slot aliases a closure input");
                }
            }
            (_, None) => return Err("async call-once lost its distinct owned execution family"),
        }
        let regions = regions
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or("lending call did not supply every captured lifetime")?;
        let mut fold =
            Bound::parameters_captured_charged(types, &parameters.explicit, regions, &pay)?;
        fold.apply_charged(types, nominal, &pay)
    }

    /// Select the flattened constructor of the authored closure, not the body.
    pub(crate) fn select_lending_constructor(
        &mut self,
        subject: TypeId,
        receiver: TypeId,
        tuple: TypeId,
        result: TypeId,
    ) -> Result<(DefId, TypeId, TypeId), &'static str> {
        use crate::types::callable::Convention;
        let Some(Kind::Closure {
            identity: closure, ..
        }) = self.types.kind(subject)
        else {
            return Err("lending constructor requires its exact closure receiver");
        };
        let actual = self
            .closures
            .async_execution(closure, receiver == subject)
            .ok_or("lending constructor lost its typed closure")?;
        let owner = actual
            .deferred()
            .ok_or("lending constructor requires an authored closure")?;
        let Some(Kind::Opaque(family, captures)) = self.types.kind(result) else {
            return Err("lending constructor lost its actual returned Future");
        };
        if self
            .opaques
            .declarations
            .get(&family)
            .is_none_or(|row| row.owner != owner)
        {
            return Err("lending constructor was selected for another Future family");
        }
        let Some(Kind::Tuple(fields)) = self.types.kind(tuple) else {
            return Err("lending constructor requires its actual trait tuple");
        };
        let (types, payments) = self.caller_input_store()?;
        let pay = |work, bytes| payments.charge(work, bytes);
        let fields = types
            .list(fields)
            .ok_or("missing authored async call fields")?;
        let count = fields.len().saturating_add(1);
        pay(count, count.saturating_mul(size_of::<TypeId>()))?;
        let mut params = Vec::with_capacity(count);
        params.push(receiver);
        params.extend_from_slice(fields);
        let parameters = types.intern_list_observed::<true>(&params, &pay)?;
        let signature = types.intern_observed::<true>(
            Kind::Function {
                bound_regions: 0,
                parameters,
                result,
                unsafe_: false,
                convention: Convention::RUST,
            },
            &pay,
        )?;
        let item = types.intern_observed::<true>(
            Kind::FunctionItem {
                item: ItemId(owner.0),
                signature,
                arguments: captures,
            },
            &pay,
        )?;
        Ok((owner, item, signature))
    }

    /// Verify the generated body's actual source Future contract without
    /// interpreting the family's own binder in the context of a caller.
    pub(in crate::sema) fn authenticate_lending_result(
        &self,
        closure: ClosureId,
        by_move: bool,
        application: TypeId,
    ) -> Result<(), &'static str> {
        let owner = self
            .closures
            .async_execution(closure, by_move)
            .and_then(Body::deferred)
            .ok_or("lending projection lost its authored declaration")?;
        let family = self
            .authored_async_family(owner)?
            .ok_or("lending projection lost its authored Future contract")?;
        if !matches!(self.types.kind(application), Some(Kind::Opaque(id, _)) if id == family.identity)
            || self.declared_call_future(closure, by_move) != Some(application)
        {
            return Err("lending projection changed the actual Future contract");
        }
        Ok(())
    }

    /// This is the uninstantiated closure's own nominal result, not the result
    /// of calling it with a particular receiver borrow.
    pub(crate) fn declared_lending_result(&self, closure: ClosureId) -> Option<TypeId> {
        self.declared_call_future(closure, false)
    }

    pub(crate) fn declared_call_future(&self, closure: ClosureId, by_move: bool) -> Option<TypeId> {
        let owner = self
            .closures
            .async_execution(closure, by_move)?
            .deferred()?;
        let [identity] = self.opaques.owners.get(&owner)?.as_slice() else {
            return None;
        };
        let declaration = self.opaques.declarations.get(identity)?;
        (declaration.owner == owner).then_some(declaration.application)
    }
}

fn lending_inputs(
    types: &mut Store,
    execution: super::Execution,
    arguments: GenericArgs,
    environment: TypeId,
    tuple: TypeId,
    pay: &impl Fn(usize, usize) -> Result<(), &'static str>,
) -> Result<LendingInputs, &'static str> {
    let Some(Kind::Closure {
        arguments: formal,
        environment: captured,
        ..
    }) = types.kind(execution.self_ty)
    else {
        return Err("lending result lost its canonical closure environment");
    };
    let Some(Kind::Function {
        parameters: inputs, ..
    }) = types.kind(execution.signature)
    else {
        return Err("lending result lost its checked body parameters");
    };
    let parameters = explicit_inputs(types, formal, arguments, pay)?;
    let mut fold = Bound::parameters_charged(types, &parameters.explicit, pay)?;
    let captured = fold.apply_charged(types, captured, pay)?;
    let [_, authored @ ..] = types.list(inputs).ok_or("missing lending parameters")? else {
        return Err("lending result lost its checked receiver parameter");
    };
    pay(
        authored.len(),
        authored.len().saturating_mul(size_of::<TypeId>()),
    )?;
    let authored = authored.to_vec();
    let actual = types.intern_list_observed::<true>(&authored, pay)?;
    let actual = types.intern_observed::<true>(Kind::Tuple(actual), pay)?;
    let authored = fold.apply_charged(types, actual, pay)?;
    Ok(LendingInputs {
        parameters,
        ports: [(captured, environment), (authored, tuple)],
    })
}

struct LendingInputs {
    parameters: CallParameters,
    ports: [(TypeId, TypeId); 2],
}

struct CallParameters {
    explicit: Vec<(ParameterId, Argument)>,
    inherited: Vec<RegionId>,
}

fn bind_inherited(
    opened: &mut [Option<RegionId>],
    inherited: Vec<RegionId>,
    expected: u32,
) -> Result<(), &'static str> {
    if inherited.len() != expected as usize || inherited.len() > opened.len() {
        return Err("lending call changed its inherited region inventory");
    }
    for (slot, caller) in opened.iter_mut().zip(inherited) {
        if slot
            .replace(caller)
            .is_some_and(|matched| matched != caller)
        {
            return Err("lending capture disagrees with its inherited closure lifetime");
        }
    }
    Ok(())
}

fn explicit_inputs(
    types: &Store,
    formal: GenericArgs,
    actual: GenericArgs,
    pay: &impl Fn(usize, usize) -> Result<(), &'static str>,
) -> Result<CallParameters, &'static str> {
    let left = types
        .arguments(formal)
        .ok_or("missing formal closure arguments")?;
    let right = types
        .arguments(actual)
        .ok_or("missing actual closure arguments")?;
    if left.len() != right.len() {
        return Err("lending result changed its authored closure arguments");
    }
    let count = left.len();
    pay(
        count,
        count.saturating_mul(size_of::<(ParameterId, Argument)>() + size_of::<RegionId>()),
    )?;
    let mut explicit = Vec::with_capacity(count);
    let mut inherited = Vec::new();
    for (formal, actual) in left.zip(right) {
        match (formal, actual) {
            (Argument::Lifetime(_), Argument::Lifetime(region)) if explicit.is_empty() => {
                inherited.push(region);
            }
            (formal, actual) => explicit.push((argument_id(types, formal)?, actual)),
        }
    }
    Ok(CallParameters {
        explicit,
        inherited,
    })
}
