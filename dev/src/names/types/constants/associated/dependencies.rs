use super::{
    Argument, ConstArgument, ConstantDispatch, ConstantUse, DefId, Evaluation, HashSet, Key,
    Missing, ReplayScope, Result, Site, selection,
};
use crate::names::types::FactResult;

#[derive(Default)]
pub(super) struct Checks {
    complete: HashSet<(Option<Site>, ConstantUse)>,
    patterns: HashSet<(Option<Site>, ConstantUse)>,
    source: HashSet<(Option<Site>, ConstantUse)>,
    active: HashSet<ConstantUse>,
    work: Vec<Event>,
}

enum Event {
    Enter(ConstantDispatch, Site),
    Leave(ConstantUse),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Check {
    Value,
    Pattern,
    Source,
}

impl Evaluation<'_, '_> {
    pub(super) fn check_dependencies(
        &mut self,
        source: Site,
        dispatch: ConstantDispatch,
        check: Check,
        body: Option<DefId>,
        scope: Option<ReplayScope>,
    ) -> Result<()> {
        if check != Check::Source {
            self.note_const_referent_initializer(dispatch.selected.declaration);
        }
        let values = self.associated_values.get_or_insert_with(Box::default);
        let mut checks = std::mem::take(&mut values.dependencies);
        let result = checks.check(self, source, dispatch, check, body, scope);
        self.associated_values
            .as_mut()
            .ok_or(Missing("associated values"))?
            .dependencies = checks;
        result
    }
}

impl Checks {
    fn check(
        &mut self,
        evaluation: &mut Evaluation<'_, '_>,
        source: Site,
        dispatch: ConstantDispatch,
        check: Check,
        body: Option<DefId>,
        scope: Option<ReplayScope>,
    ) -> Result<()> {
        self.active.clear();
        self.work.clear();
        self.work.push(Event::Enter(dispatch, source));
        let pattern = check == Check::Pattern;
        let cache = match check {
            Check::Pattern => &mut self.patterns,
            Check::Value => &mut self.complete,
            Check::Source => &mut self.source,
        };
        let mut budget = 1_000_000usize;
        let owner = scope.map(|scope| scope.body);
        while let Some(event) = self.work.pop() {
            budget = budget.checked_sub(1).ok_or_else(|| {
                evaluation.checker.error(
                    source,
                    "associated constant dependency work budget exhausted",
                )
            })?;
            let (dispatch, edge) = match event {
                Event::Enter(dispatch, edge) if !cache.contains(&(owner, dispatch.selected)) => {
                    (dispatch, edge)
                }
                Event::Enter(..) => continue,
                Event::Leave(selection) => {
                    self.active.remove(&selection);
                    cache.insert((owner, selection));
                    continue;
                }
            };
            let selection = dispatch.selected;
            if !self.active.insert(selection) {
                if check == Check::Source {
                    continue;
                }
                let functions = &evaluation.checker.typed.functions;
                let source = body
                    .and_then(|def| {
                        functions
                            .binary_search_by_key(&def, |function| function.def)
                            .ok()
                            .map(|index| functions[index].body)
                    })
                    .unwrap_or(edge);
                return Err(evaluation
                    .checker
                    .error(source, "cycle in associated constant dependencies"));
            }
            self.work.push(Event::Leave(selection));
            if evaluation
                .checker
                .graph
                .def(selection.declaration)
                .site
                .is_none()
            {
                continue;
            }
            let typed = &evaluation.checker.typed;
            let index = typed
                .initializers
                .binary_search_by_key(&selection.declaration, |init| init.def)
                .map_err(|_| {
                    evaluation
                        .checker
                        .error(source, "selected associated constant has no initializer")
                })?;
            let root = typed.initializers[index].value;
            evaluation.require_facts(Key::Initializer(index))?;
            let facts = evaluation.checker.typed.traits.constants()?;
            if pattern && let Some(params) = facts.parameter_uses.get(&root) {
                for &(site, def) in params {
                    if evaluation.selected_parameter(selection, def).is_none() {
                        return Err(evaluation
                            .checker
                            .error(site, "constant value retains an unresolved const parameter"));
                    }
                }
            }
            let len = facts.dependencies.get(&root).map_or(0, Vec::len);
            for index in (0..len).rev() {
                let facts = evaluation.checker.typed.traits.constants()?;
                let site = facts.dependencies[&root][index];
                let (declared, selected) = facts
                    .use_at(site)
                    .ok_or(Missing("associated constant use"))?;
                let scope = if pattern {
                    scope.map(|scope| ReplayScope {
                        blame: root,
                        ..scope
                    })
                } else {
                    scope
                };
                match evaluation.resolve_associated_use(
                    site,
                    declared,
                    selected,
                    Some(dispatch),
                    scope,
                ) {
                    Ok((dependency, _)) => {
                        if pattern && evaluation.checker.inspect_traits {
                            evaluation.retain_symbolic_pattern_dispatch(dispatch, dependency)?;
                        }
                        self.work.push(Event::Enter(dependency, site));
                    }
                    Err(error) if pattern && error.has_message(selection::SYMBOLIC) => {
                        return Err(evaluation.checker.error(source, selection::SYMBOLIC));
                    }
                    Err(error) if pattern || error.has_message(selection::CALLER_PREMISE) => {
                        return Err(error);
                    }
                    Err(_) => {}
                }
            }
        }
        Ok(())
    }
}

impl Evaluation<'_, '_> {
    fn retain_symbolic_pattern_dispatch(
        &mut self,
        parent: ConstantDispatch,
        dependency: ConstantDispatch,
    ) -> FactResult<()> {
        let types = &self.checker.typed.types;
        if dependency.implementation.is_some()
            || !types
                .arguments
                .get(dependency.selected.arguments)
                .iter()
                .any(|arg| match *arg {
                    Argument::Type(ty) => types.has_parameters(ty.concrete().unwrap()),
                    Argument::Const(value) => matches!(value, ConstArgument::Parameter(_)),
                })
        {
            return Ok(());
        }
        // An inherent dependency in a symbolic pattern has a completed
        // selection even if evaluating the initializer skips that branch.
        self.record_associated_dispatch(dependency.selected, dependency.selected)?;
        if parent.implementation.is_none() {
            self.record_associated_dispatch(parent.selected, parent.selected)?;
        }
        Ok(())
    }
}
