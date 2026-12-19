use super::super::constants::{ConstantCallable, Value};
use super::super::declarations::traits::{
    Assumptions, Evidence, UNSATISFIED,
    constants::{ConstantDispatch, ConstantImpl, ConstantOperand, ConstantUse},
};
use super::{
    Argument, Checker, ConstArgument, DefId, Instance, List, Missing, Result, Selection, Shape,
    Site, Substitute, Terms, TypeId, regions,
};

pub(in crate::names::types) struct ConstantDemand {
    pub(in crate::names::types) source: Site,
    pub(in crate::names::types) operand: ConstantOperand,
    pub(in crate::names::types) body: DefId,
    pub(in crate::names::types) ty: TypeId,
    pub(in crate::names::types) dispatch: ConstantDispatch,
}

impl Selection {
    pub(super) fn complete_instance_values(&mut self, checker: &mut Checker<'_>) -> Result<()> {
        let mut callables = Vec::new();
        let mut first_constant = 0;
        let mut first_instance = 0;
        loop {
            while first_constant < self.instances.constant_demands.len() {
                checker.prepare_applications()?;
                let constants = self.constant_storage.get_or_insert_with(Box::default);
                checker.evaluate_runtime_associated_constants(
                    &self.instances,
                    first_constant,
                    constants,
                )?;
                // Function addresses in a selected value are specialization
                // roots. Those bodies can in turn demand selected values.
                std::mem::swap(&mut callables, &mut constants.callables);
                if checker.typed.types.has_object_types() {
                    for index in first_constant..self.instances.constant_demands.len() {
                        let demand = &self.instances.constant_demands[index];
                        let data = checker
                            .typed
                            .data
                            .as_ref()
                            .ok_or(Missing("constant data"))?;
                        if let Some((_, value)) = data.associated_value(demand.body, demand.operand)
                        {
                            self.request_constant_tables(checker, demand.source, value)?;
                        }
                    }
                }
                first_constant = self.instances.constant_demands.len();
                for (site, callable) in callables.drain(..) {
                    self.select_value_callable(checker, site, callable)?;
                    self.visit(checker)?;
                }
            }
            self.opaque_storage
                .complete(checker, &mut self.terms, &mut self.trait_proof)?;
            checker.prepare_applications()?;
            checker.complete_instance_promotions(&self.instances, first_instance)?;
            let inline =
                checker.complete_imported_inline_constants(&self.instances, first_instance)?;
            first_instance = self.instances.bodies.len();
            let selected = self.select_inline_value_callables(checker, &inline)?;
            if !selected
                && !self.object_tables_pending()
                && checker
                    .typed
                    .reflected_tables
                    .get()
                    .is_none_or(std::collections::VecDeque::is_empty)
            {
                break;
            }
            self.visit(checker)?;
        }
        self.instances.constant_demands = Vec::new();
        checker.finish_runtime_associated_constants(first_constant != 0);
        Ok(())
    }

    /// Selects the callables named by imported inline values, as
    /// `visit_inline_value` does for local ones. A value is computed with
    /// the instance's erased arguments, so a caller-scoped instance's own
    /// selections do not name its callables. Returns whether any were found.
    fn select_inline_value_callables(
        &mut self,
        checker: &mut Checker<'_>,
        values: &[(Site, Value)],
    ) -> Result<bool> {
        if values.is_empty() {
            return Ok(false);
        }
        let data = checker
            .typed
            .data
            .as_ref()
            .ok_or(Missing("constant data"))?;
        let storage = self.constant_storage.get_or_insert_with(Box::default);
        for &(site, value) in values {
            storage.collect_value(data, site, value);
        }
        let callables = std::mem::take(&mut storage.callables);
        let selected = !callables.is_empty();
        for (site, callable) in callables {
            self.select_value_callable(checker, site, callable)?;
            self.visit(checker)?;
        }
        Ok(selected)
    }

    pub(super) fn visit_inline_value(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
    ) -> Result<()> {
        let work = self.work.last_mut().ok_or(Missing("work item"))?;
        let body = if let Some(index) = work.instance {
            let instance = &self.instances.bodies[index];
            if !work.completed_inline {
                self.opaque_storage
                    .complete(checker, &mut self.terms, &mut self.trait_proof)?;
                checker.prepare_applications()?;
                checker.complete_instance_inline_constants(instance, &mut self.inline)?;
                work.completed_inline = true;
            }
            instance.symbol
        } else {
            work.def
        };
        let Some(data) = &checker.typed.data else {
            return Ok(());
        };
        if let Some((_, value)) = data.inline_value(body, site) {
            let storage = self.constant_storage.get_or_insert_with(Box::default);
            storage.collect_value(data, site, value.value);
            self.value_callables
                .extend(storage.callables.drain(..).rev());
            if checker.typed.types.has_object_types() && work.instance.is_some() {
                self.request_constant_tables(checker, site, value)?;
            }
        }
        Ok(())
    }

    pub(super) fn select_value_callable(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        callable: ConstantCallable,
    ) -> Result<()> {
        match callable {
            ConstantCallable::Ordinary(def) => self.push_ordinary(&checker.typed, def)?,
            ConstantCallable::Specialized(item) => match checker.typed.types.get(item) {
                Shape::Item(def, _, arguments, ..) => {
                    self.select_callable(checker, site, None, item, def, arguments)?;
                }
                Shape::Closure(id, _, arguments, _) => {
                    let body = self.select_closure(checker, site, item, id, arguments)?;
                    self.reference_closure(checker.graph, body);
                }
                _ => unreachable!(),
            },
        }
        Ok(())
    }

    pub(super) fn select_constant(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        def: DefId,
        instance: Option<usize>,
    ) -> Result<()> {
        let typed = &mut checker.typed;
        let facts = typed.traits.constants()?;
        let selection = facts
            .use_at(site)
            .ok_or(Missing("associated constant use"))?;
        let ty =
            typed.facts[site.file.index()][site.node.index()].ok_or(Missing("expression type"))?;
        self.select_constant_operand(
            checker,
            (site, ConstantOperand::Local(site)),
            (def, instance),
            ty,
            selection,
        )
    }

    pub(super) fn select_constant_operand(
        &mut self,
        checker: &mut Checker<'_>,
        (site, operand): (Site, ConstantOperand),
        (def, instance): (DefId, Option<usize>),
        mut ty: TypeId,
        (mut declared, mut dispatch): (ConstantUse, Option<ConstantDispatch>),
    ) -> Result<()> {
        let body = if let Some(index) = instance {
            let instance = &self.instances.bodies[index];
            ty = instance.ty(ty);
            declared = specialize_use(checker, &mut self.terms, site, instance, declared)?;
            if let Some(dispatch) = &mut dispatch {
                dispatch.selected =
                    specialize_use(checker, &mut self.terms, site, instance, dispatch.selected)?;
                if let Some(implementation) = &mut dispatch.implementation {
                    implementation.trait_arguments = declared.arguments;
                    implementation.trait_lifetimes = declared.lifetimes;
                    implementation.arguments = specialize_use(
                        checker,
                        &mut self.terms,
                        site,
                        instance,
                        ConstantUse {
                            declaration: implementation.owner,
                            arguments: implementation.arguments,
                            lifetimes: implementation.lifetimes,
                        },
                    )?
                    .arguments;
                }
            }
            instance.symbol
        } else {
            def
        };
        let dispatch = if let Some(dispatch) = dispatch {
            dispatch
        } else {
            let application = declared
                .application(&mut checker.typed)
                .ok_or_else(|| checker.error(site, UNSATISFIED))?;
            let mut proof = regions::Proof::default();
            proof.start(0, 0, &[]);
            let Some(Evidence::Implemented {
                implementation,
                arguments,
                lifetimes,
            }) = self.trait_proof.check_application(
                checker,
                site,
                &mut self.terms,
                &Assumptions::default(),
                application,
                &mut proof,
            )?
            else {
                return Err(
                    checker.error(site, "concrete dispatch cannot use a symbolic assumption")
                );
            };
            proof.check(checker.graph, site)?;
            let selected = checker
                .typed
                .traits
                .constants()?
                .selected(implementation.owner, declared.declaration)
                .ok_or_else(|| checker.error(site, UNSATISFIED))?;
            ConstantDispatch {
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
            }
        };
        self.instances.constant_demands.push(ConstantDemand {
            source: site,
            operand,
            body,
            ty,
            dispatch,
        });
        Ok(())
    }
}

fn specialize_use(
    checker: &mut Checker<'_>,
    terms: &mut Terms,
    site: Site,
    instance: &Instance,
    use_: ConstantUse,
) -> Result<ConstantUse> {
    if use_.arguments == List::EMPTY {
        return Ok(use_);
    }
    let typed = &mut checker.typed;
    let formals = typed.templates[&instance.def].formals(&typed.templates);
    let args = typed.types.arguments.get(instance.arguments).to_vec();
    let argument = |def| {
        let slot = formals.binary_search_by_key(&def, |&(def, _)| def).ok()?;
        Some(args[formals[slot].1 as usize])
    };
    let mut result = typed.types.arguments.get(use_.arguments).to_vec();
    terms.reset();
    let mut substitution = Substitute::new(&mut typed.types, terms, checker.graph, site, argument);
    for arg in &mut result {
        *arg = match *arg {
            Argument::Type(ty) => Argument::Type(substitution.apply(ty.resolved_type()?)?),
            Argument::Const(ConstArgument::Parameter(def)) => argument(def).unwrap_or(*arg),
            Argument::Const(_) => *arg,
        };
    }
    for arg in &mut result {
        if let Argument::Type(ty) = arg {
            *ty = checker
                .normalize_projected_storage(site, ty.resolved_type()?)?
                .into();
        }
    }
    Ok(ConstantUse {
        arguments: checker.typed.types.arguments.intern(&result),
        ..use_
    })
}
