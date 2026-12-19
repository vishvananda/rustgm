use super::super::control::ConstantFrame;
use super::{
    Argument, Checker, ConstArgument, ConstantDispatch, ConstantUse, DefId, Evaluation, Function,
    HashMap, HashSet, Missing, OwnerKind, Region, ReplayScope, Result, Shape, Site, TypeId,
    TypedCrate, Types, instances, query, regions, store,
};
use crate::names::types::declarations::generics::Generics;
use crate::names::types::declarations::generics::substitute::Substitute;
use crate::names::types::declarations::receivers::Owner;
use crate::names::types::declarations::traits::constants::ConstantImpl;
use crate::names::types::declarations::traits::{Application, Assumptions, Evidence, TraitProof};
use crate::names::types::regions::substitute::Substitution;
use crate::names::types::terms::Terms;

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(super) enum DependencyOwner {
    Associated(ConstantDispatch),
    Call(TypeId),
    Instance(DefId),
    Unscoped,
}

pub(super) struct ReplayScopes {
    bodies: HashMap<Site, Function>,
    proof: regions::Proof,
}

impl ReplayScopes {
    fn new(typed: &TypedCrate) -> Result<Self> {
        let requested: HashSet<_> = typed.traits.constants()?.replay_bodies().collect();
        Ok(Self {
            bodies: typed
                .functions
                .iter()
                .chain(&typed.closures)
                .filter(|function| requested.contains(&function.body))
                .map(|&function| (function.body, function))
                .collect(),
            proof: regions::Proof::default(),
        })
    }

    fn open(&mut self, typed: &TypedCrate, scope: ReplayScope) -> Option<&mut regions::Proof> {
        let function = self.bodies.get(&scope.body)?;
        let Shape::Function { binders, .. } = typed.types.get(function.signature) else {
            unreachable!()
        };
        let universals = typed
            .contracts
            .body_universals
            .get(&function.def)
            .copied()
            .unwrap_or(binders);
        self.proof.start(universals, 0, &[]);
        self.proof
            .signature(typed, function.signature, function.def, scope.body);
        Some(&mut self.proof)
    }
}

impl Evaluation<'_, '_> {
    pub(in crate::names::types::constants) fn specialized_constant_type(
        &mut self,
        site: Site,
    ) -> Result<TypeId> {
        let ty = self.specialize_call_type(site, self.constant_type(site))?;
        self.specialize_associated_type(site, ty)
    }

    pub(in crate::names::types::constants) fn specialize_associated_type(
        &mut self,
        site: Site,
        ty: TypeId,
    ) -> Result<TypeId> {
        if !self.checker.for_lowir || !self.checker.typed.types.has_parameters(ty) {
            return Ok(ty);
        }
        let Some(dispatch) = self.active_dispatch() else {
            return Ok(ty);
        };
        let (query::Access::Query(checker) | query::Access::Complete(checker)) = &mut self.checker
        else {
            return Ok(ty);
        };
        let parent = dispatch.selected;
        let owner = checker
            .typed
            .traits
            .constant_owner(parent.declaration)
            .ok_or(Missing("owner of an associated constant"))?;
        let types = &mut checker.typed.types;
        let arguments = types.arguments.get(parent.arguments).to_vec();
        let lifetimes = types.region_lists.get(parent.lifetimes).to_vec();
        let argument = owner_arguments(&checker.generics, owner, &arguments);
        let mut terms = Terms::default();
        let mut substitute = Substitute::new(types, &mut terms, checker.graph, site, argument);
        if !lifetimes.is_empty() {
            substitute = substitute.with_region_arguments(&lifetimes);
        }
        Ok(substitute.apply(ty)?.resolved_type()?)
    }

    pub(in crate::names::types::constants) fn specialize_call_type(
        &mut self,
        site: Site,
        ty: TypeId,
    ) -> Result<TypeId> {
        let Some(control) = &mut self.control else {
            return Ok(ty);
        };
        let Some(&(_, application)) = control.calls.last() else {
            return Ok(ty);
        };
        if !self.checker.typed.types.has_parameters(ty) && !self.checker.typed.types.has_regions(ty)
        {
            return Ok(ty);
        }
        let key = (application, ty);
        if let Some(&selected) = control.specialized.get(&key) {
            return Ok(selected);
        }
        let (query::Access::Query(checker) | query::Access::Complete(checker)) = &mut self.checker
        else {
            return Ok(ty);
        };
        let (def, arguments, lifetimes) = application
            .parts(&checker.typed.types)
            .ok_or(Missing("constant application arguments"))?;
        let arguments = checker.typed.types.arguments.get(arguments).to_vec();
        let lifetimes = checker.typed.types.region_lists.get(lifetimes).to_vec();
        let owner = match application {
            ConstantFrame::Associated(_) => checker.typed.traits.constant_owner(def),
            ConstantFrame::Callable(_) => None,
        };
        let argument = frame_arguments(
            &checker.generics,
            &checker.typed.templates,
            def,
            owner,
            &arguments,
        );
        let mut terms = Terms::default();
        let mut substitute = Substitute::new(
            &mut checker.typed.types,
            &mut terms,
            checker.graph,
            site,
            argument,
        );
        if !lifetimes.is_empty() {
            substitute = substitute.with_const_body_regions(&lifetimes)?;
        }
        let selected = substitute.apply(ty)?.resolved_type()?;
        if control.specialized.len() < 65_536 {
            control.specialized.insert(key, selected);
        }
        Ok(selected)
    }

    pub(super) fn specialize_call_dispatch(
        &mut self,
        site: Site,
        mut dispatch: ConstantDispatch,
    ) -> Result<ConstantDispatch> {
        dispatch.selected = self.specialize_call_use(site, dispatch.selected)?;
        if let Some(implementation) = &mut dispatch.implementation {
            (implementation.lifetimes, implementation.arguments) = self.specialize_call_inputs(
                site,
                implementation.lifetimes,
                implementation.arguments,
            )?;
            (
                implementation.trait_lifetimes,
                implementation.trait_arguments,
            ) = self.specialize_call_inputs(
                site,
                implementation.trait_lifetimes,
                implementation.trait_arguments,
            )?;
        }
        Ok(dispatch)
    }

    pub(super) fn specialize_call_use(
        &mut self,
        site: Site,
        mut use_: ConstantUse,
    ) -> Result<ConstantUse> {
        (use_.lifetimes, use_.arguments) =
            self.specialize_call_inputs(site, use_.lifetimes, use_.arguments)?;
        Ok(use_)
    }

    fn specialize_call_inputs(
        &mut self,
        site: Site,
        regions: store::List,
        list: store::List,
    ) -> Result<(store::List, store::List)> {
        let frame = self
            .control
            .as_ref()
            .and_then(|control| control.calls.last())
            .map(|&(_, frame)| frame);
        let instance = if frame.is_none() { self.instance } else { None };
        let context = frame
            .map(|frame| {
                frame
                    .parts(&self.checker.typed.types)
                    .ok_or(Missing("constant call frame"))
            })
            .transpose()?
            .or_else(|| {
                instance.map(|instance| (instance.def, instance.arguments, store::List::EMPTY))
            });
        let Some((def, applied, lifetimes)) = context else {
            return Ok((regions, list));
        };
        let (query::Access::Query(checker) | query::Access::Complete(checker)) = &mut self.checker
        else {
            return Ok((regions, list));
        };
        let applied = match instance {
            Some(instance) => instance.erased_arguments(&mut checker.typed.types)?,
            None => applied,
        };
        let types = &mut checker.typed.types;
        let lifetimes = types.region_lists.get(lifetimes).to_vec();
        let regions = if regions == store::List::EMPTY || lifetimes.is_empty() {
            regions
        } else {
            let selected: Vec<_> = types
                .region_lists
                .get(regions)
                .iter()
                .map(|&region| match region {
                    Region::Bound { depth: 0, index } => {
                        lifetimes.get(index as usize).copied().unwrap_or(region)
                    }
                    _ => region,
                })
                .collect();
            types.region_lists.intern(&selected)
        };
        if lifetimes.is_empty()
            && (applied == store::List::EMPTY || !parameterized_arguments(types, list))
        {
            return Ok((regions, list));
        }
        let captures = types.arguments.get(applied).to_vec();
        let mut arguments = types.arguments.get(list).to_vec();
        let owner = if matches!(frame, Some(ConstantFrame::Associated(_))) {
            checker.typed.traits.constant_owner(def)
        } else {
            None
        };
        let lookup = frame_arguments(
            &checker.generics,
            &checker.typed.templates,
            def,
            owner,
            &captures,
        );
        let mut terms = Terms::default();
        let mut apply = Substitute::new(types, &mut terms, checker.graph, site, lookup);
        if !lifetimes.is_empty() {
            apply = apply.with_region_arguments(&lifetimes);
        }
        for argument in &mut arguments {
            *argument = match *argument {
                Argument::Type(ty) => Argument::Type(apply.apply(ty.resolved_type()?)?),
                Argument::Const(ConstArgument::Parameter(def)) => lookup(def).unwrap_or(*argument),
                Argument::Const(_) => *argument,
            };
        }
        Ok((regions, types.arguments.intern(&arguments)))
    }
    pub(super) fn instantiate_associated_dependency(
        &mut self,
        site: Site,
        dispatch: ConstantDispatch,
        parent: ConstantDispatch,
    ) -> Result<ConstantDispatch> {
        if matches!(self.checker, query::Access::Read(_)) {
            return Ok(self.rebase_owner_dependency(dispatch, parent)?);
        }
        let captures = parent.selected;
        let types = &self.checker.typed.types;
        let dependent = |use_: ConstantUse| {
            captures.lifetimes != store::List::EMPTY && use_.has_regions(types)
                || captures.arguments != store::List::EMPTY
                    && parameterized_arguments(types, use_.arguments)
        };
        if !dependent(dispatch.selected)
            && !dispatch.implementation.is_some_and(|implementation| {
                let member = implementation.member(dispatch.selected.declaration);
                dependent(member)
                    || dependent(ConstantUse {
                        arguments: implementation.arguments,
                        lifetimes: implementation.lifetimes,
                        ..member
                    })
            })
        {
            return Ok(dispatch);
        }
        let values = self
            .associated_values
            .as_mut()
            .ok_or(Missing("associated values"))?;
        let completed = values
            .instantiated_selections
            .get_or_insert_with(Box::default);
        let key = (captures, dispatch);
        if let Some(&instantiated) = completed.get(&key) {
            return Ok(instantiated);
        }
        let checker = match &mut self.checker {
            query::Access::Query(checker) | query::Access::Complete(checker) => checker,
            query::Access::Read(_) => unreachable!(),
        };
        let mut terms = Terms::default();
        let selected = instantiated_use(checker, &mut terms, site, dispatch.selected, captures)?;
        let implementation = if let Some(mut implementation) = dispatch.implementation {
            let mut inputs = |arguments, lifetimes| {
                if arguments == dispatch.selected.arguments
                    && lifetimes == dispatch.selected.lifetimes
                {
                    return Ok(selected);
                }
                instantiated_use(
                    checker,
                    &mut terms,
                    site,
                    ConstantUse {
                        lifetimes,
                        arguments,
                        ..dispatch.selected
                    },
                    captures,
                )
            };
            let applied = inputs(implementation.arguments, implementation.lifetimes)?;
            (implementation.arguments, implementation.lifetimes) =
                (applied.arguments, applied.lifetimes);
            let applied = inputs(
                implementation.trait_arguments,
                implementation.trait_lifetimes,
            )?;
            (
                implementation.trait_arguments,
                implementation.trait_lifetimes,
            ) = (applied.arguments, applied.lifetimes);
            Some(implementation)
        } else {
            None
        };
        let instantiated = ConstantDispatch {
            selected,
            implementation,
        };
        if completed.len() < 65_536 {
            completed.insert(key, instantiated);
        }
        Ok(instantiated)
    }

    pub(super) fn select_associated_dependency(
        &mut self,
        site: Site,
        declared: ConstantUse,
        parent: Option<ConstantDispatch>,
        scope: Option<ReplayScope>,
    ) -> Result<ConstantDispatch> {
        let owner = if let Some(parent) = parent {
            DependencyOwner::Associated(parent)
        } else if let Some(&(_, frame)) = self
            .control
            .as_ref()
            .and_then(|control| control.calls.last())
        {
            match frame {
                ConstantFrame::Callable(item) => DependencyOwner::Call(item),
                ConstantFrame::Associated(_) => DependencyOwner::Associated(
                    self.active_dispatch().ok_or(Missing("active dispatch"))?,
                ),
            }
        } else {
            self.instance.map_or(DependencyOwner::Unscoped, |instance| {
                DependencyOwner::Instance(instance.symbol)
            })
        };
        let key = (owner, scope.map(|scope| scope.body), declared);
        if let Some(&dispatch) = self
            .associated_values
            .as_ref()
            .and_then(|values| values.dependent_selections.as_ref())
            .and_then(|completed| completed.get(&key))
        {
            return Ok(dispatch);
        }
        let declared = if parent.is_none() {
            self.specialize_call_use(site, declared)?
        } else {
            declared
        };
        let replay = matches!(self.checker, query::Access::Complete(_));
        let checker = match &mut self.checker {
            query::Access::Query(checker) | query::Access::Complete(checker) => checker,
            query::Access::Read(checker) => return Err(checker.error(site, SYMBOLIC)),
        };
        let mut terms = Terms::default();
        let declared = if let Some(parent) = parent {
            instantiated_use(checker, &mut terms, site, declared, parent.selected)?
        } else {
            declared
        };
        let dispatch =
            if let Some(dispatch) = Self::selected_dependency(checker, site, declared, parent)? {
                dispatch
            } else {
                let values = self.associated_values.get_or_insert_with(Box::default);
                let scopes = if let Some(scope) = scope.filter(|_| replay) {
                    if values.scopes.is_none() {
                        values.scopes = Some(Box::new(ReplayScopes::new(&checker.typed)?));
                    }
                    values.scopes.as_deref_mut().map(|scopes| (scope, scopes))
                } else {
                    None
                };
                checker.select_concrete_constant(site, &mut terms, declared, replay, scopes)?
            };
        let completed = self
            .associated_values
            .get_or_insert_with(Box::default)
            .dependent_selections
            .get_or_insert_with(Box::default);
        if completed.len() < 65_536 {
            completed.insert(key, dispatch);
        }
        Ok(dispatch)
    }

    fn selected_dependency(
        checker: &mut Checker<'_>,
        site: Site,
        declared: ConstantUse,
        parent: Option<ConstantDispatch>,
    ) -> Result<Option<ConstantDispatch>> {
        let Some(implementation) = parent
            .and_then(|parent| parent.implementation)
            .filter(|implementation| implementation.member(declared.declaration) == declared)
        else {
            return Ok(None);
        };
        // The parent already selected this exact trait application. An
        // imported selection can arrive before its member table is loaded.
        let selected = |checker: &Checker<'_>| {
            Self::associated_member(&checker.typed, implementation, declared.declaration)
        };
        if let Some(dispatch) = selected(checker) {
            return Ok(Some(dispatch));
        }
        if let Some(application) = declared.application(&mut checker.typed) {
            checker.demand_impls_for_subject(site, application.definition, application.subject)?;
        }
        Ok(selected(checker))
    }
}

pub(super) const SYMBOLIC: &str = "concrete dispatch cannot use a symbolic assumption";
pub(super) const CALLER_PREMISE: &str =
    "source initializer declared lifetime premise is not paid by caller inputs";

pub(super) fn parameterized_arguments(types: &Types, arguments: store::List) -> bool {
    types
        .arguments
        .get(arguments)
        .iter()
        .any(|&argument| match argument {
            Argument::Type(ty) => ty.may_have_parameters(types),
            Argument::Const(value) => matches!(value, ConstArgument::Parameter(_)),
        })
}

impl Checker<'_> {
    pub(super) fn select_concrete_constant(
        &mut self,
        site: Site,
        terms: &mut Terms,
        declared: ConstantUse,
        replay: bool,
        scope: Option<(ReplayScope, &mut ReplayScopes)>,
    ) -> Result<ConstantDispatch> {
        let declared = self.normalize_constant_inputs(site, declared)?;
        let application = declared
            .application(&mut self.typed)
            .ok_or_else(|| self.error(site, SYMBOLIC))?;
        let is_closed = self.closed_trait(application);
        let mut closed = regions::Proof::default();
        let (proof, blame) = if let Some((scope, scopes)) = scope
            && !is_closed
            && let Some(proof) = scopes.open(&self.typed, scope)
            && application.has_proof_inputs(&self.typed, proof)
        {
            (proof, Some(scope.blame))
        } else {
            if !(is_closed || replay && application.has_runtime_inputs(&self.typed)) {
                return Err(self.error(site, SYMBOLIC));
            }
            closed.start(0, 0, &[]);
            (&mut closed, None)
        };
        if self
            .graph
            .role(crate::names::source_bindings::Role::FieldOffset)
            == Some(declared.declaration)
            && self.builtin_field(site, application)?.is_some()
        {
            return Ok(ConstantDispatch {
                selected: declared,
                implementation: None,
            });
        }
        if self.status.aggregate_properties_ready {
            return self.with_demanded_storage(|checker| {
                checker.prove_concrete_constant(site, terms, declared, application, proof, blame)
            });
        }
        self.prove_concrete_constant(site, terms, declared, application, proof, blame)
    }

    fn normalize_constant_inputs(
        &mut self,
        site: Site,
        mut value: ConstantUse,
    ) -> Result<ConstantUse> {
        let types = &self.typed.types;
        if !types
            .arguments
            .get(value.arguments)
            .iter()
            .any(|input| matches!(input, Argument::Type(ty) if ty.may_contain_projection(types)))
        {
            return Ok(value);
        }
        let mut inputs = types.arguments.get(value.arguments).to_vec();
        for input in &mut inputs {
            if let Argument::Type(ty) = input {
                *ty = self
                    .normalize_projected_storage(site, ty.resolved_type()?)?
                    .into();
            }
        }
        value.arguments = self.typed.types.arguments.intern(&inputs);
        Ok(value)
    }

    fn prove_concrete_constant(
        &mut self,
        site: Site,
        terms: &mut Terms,
        declared: ConstantUse,
        application: Application,
        proof: &mut regions::Proof,
        blame: Option<Site>,
    ) -> Result<ConstantDispatch> {
        let inherited = proof.requirement_count();
        let Some(Evidence::Implemented {
            implementation,
            arguments,
            lifetimes,
        }) = TraitProof::default().check_application(
            self,
            site,
            terms,
            &Assumptions::default(),
            application,
            proof,
        )?
        else {
            return Err(self.error(site, SYMBOLIC));
        };
        proof.prove_capabilities(&self.typed, self.graph, site, [])?;
        if let Some(blame) = blame {
            proof.relabel_requirements(inherited, blame);
            proof.check_outlives(self.graph, blame, CALLER_PREMISE)?;
        } else {
            proof.check(self.graph, site)?;
        }
        let selected = self
            .typed
            .traits
            .constants()?
            .selected(implementation.owner, declared.declaration)
            .ok_or_else(|| self.error(site, SYMBOLIC))?;
        Ok(ConstantDispatch {
            selected: if selected == declared.declaration {
                declared
            } else {
                ConstantUse {
                    declaration: selected,
                    lifetimes,
                    arguments,
                }
            },
            implementation: Some(ConstantImpl {
                owner: implementation.owner,
                arguments,
                lifetimes,
                trait_arguments: declared.arguments,
                trait_lifetimes: declared.lifetimes,
            }),
        })
    }
}

fn instantiated_use(
    checker: &mut Checker<'_>,
    terms: &mut Terms,
    source: Site,
    declared: ConstantUse,
    parent: ConstantUse,
) -> Result<ConstantUse> {
    let typed = &mut checker.typed;
    let owner = typed
        .traits
        .constant_owner(parent.declaration)
        .ok_or(Missing("owner of an associated constant"))?;
    let captures = typed.types.arguments.get(parent.arguments).to_vec();
    let lifetimes = typed.types.region_lists.get(parent.lifetimes).to_vec();
    let mut nested = typed.types.arguments.get(declared.arguments).to_vec();
    let argument = owner_arguments(&checker.generics, owner, &captures);
    let mut substitute = Substitute::new(&mut typed.types, terms, checker.graph, source, argument);
    if !lifetimes.is_empty() {
        substitute = substitute.with_region_arguments(&lifetimes);
    }
    for item in &mut nested {
        *item = match *item {
            Argument::Type(ty) => Argument::Type(substitute.apply(ty.resolved_type()?)?),
            Argument::Const(ConstArgument::Parameter(def)) => argument(def).unwrap_or(*item),
            Argument::Const(_) => *item,
        };
    }
    let regions = if lifetimes.is_empty() || declared.lifetimes == store::List::EMPTY {
        declared.lifetimes
    } else {
        let env = Substitution {
            arguments: &lifetimes,
            captures: &[],
            remove_binder: true,
        };
        let applied: Vec<_> = typed
            .types
            .region_lists
            .get(declared.lifetimes)
            .iter()
            .map(|&region| env.region(region, 0))
            .collect();
        typed.types.region_lists.intern(&applied)
    };
    Ok(ConstantUse {
        arguments: typed.types.arguments.intern(&nested),
        lifetimes: regions,
        ..declared
    })
}

fn owner_arguments<'a>(
    generics: &'a Generics,
    owner: Owner,
    captures: &'a [Argument],
) -> impl Fn(DefId) -> Option<Argument> + Copy + 'a {
    let (environment, subject, captures) = match owner.kind {
        OwnerKind::Trait(def) => (
            def,
            captures.first().copied(),
            captures.get(1..).unwrap_or_default(),
        ),
        _ => (owner.self_def, None, captures),
    };
    move |def| {
        if def == owner.self_def && subject.is_some() {
            subject
        } else {
            generics.argument(environment, captures, def)
        }
    }
}

fn frame_arguments<'a>(
    generics: &'a Generics,
    templates: &'a HashMap<DefId, instances::Template>,
    def: DefId,
    owner: Option<Owner>,
    captures: &'a [Argument],
) -> impl Fn(DefId) -> Option<Argument> + Copy + 'a {
    let associated = owner.map(|owner| owner_arguments(generics, owner, captures));
    move |parameter| {
        if let Some(lookup) = associated {
            lookup(parameter)
        } else {
            templates
                .get(&def)
                .and_then(|template| template.argument(templates, captures, parameter))
                .or_else(|| generics.argument(def, captures, parameter))
        }
    }
}
