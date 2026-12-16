use super::super::regions::substitute::shift;
use super::{
    Body, DefId, HashMap, HashSet, Missing, Region, Result, Shape, Site, Term, TypeId,
    declarations, store,
};
use declarations::generics::{
    Argument, ConstArgument,
    substitute::{OpaqueDefinition, Substitute},
};
use std::cell::Cell;
use store::OpaqueId;

pub(super) struct Definition {
    owner: DefId,
    source: Site,
    applications: HashMap<TypeId, Term>,
}

impl Body<'_, '_> {
    pub(super) fn named_opaque_application_for_hint(&self, hint: Option<Term>) -> Option<TypeId> {
        let applications = &self.named_opaque_definition.as_ref()?.applications;
        let terms = &self.scratch.terms;
        let hint = terms.find_root(hint?);
        let mut matches = applications.iter().filter_map(|(&application, &term)| {
            (hint == terms.find_root(term)).then_some(application)
        });
        let application = matches.next()?;
        matches.next().is_none().then_some(application)
    }

    pub(super) fn open_named_opaque_result(
        &mut self,
        owner: DefId,
        declared: TypeId,
    ) -> Result<Option<Term>> {
        let source = self.checker.graph.def(owner).source_site()?;
        if self
            .checker
            .graph
            .defining_opaque_aliases(source)
            .is_empty()
        {
            return Ok(None);
        }
        self.named_opaque_definition = Some(Box::new(Definition {
            owner,
            source,
            applications: HashMap::default(),
        }));
        let result = self.open_named_opaque_annotation(declared.into())?;
        self.return_type = Some(result);
        Ok(Some(result))
    }

    pub(super) fn open_named_opaque_annotation(&mut self, term: Term) -> Result<Term> {
        let Some(definition) = &mut self.named_opaque_definition else {
            return Ok(term);
        };
        let typed = &mut self.checker.typed;
        let terms = &mut self.scratch.terms;
        let Some(ty) = terms
            .finish_known(&mut typed.types, term)
            .map_err(|failure| {
                self.checker
                    .graph
                    .type_diagnostic(definition.source, failure.message())
            })?
        else {
            return Ok(term);
        };
        let graph = self.checker.graph;
        let aliases = graph.defining_opaque_aliases(definition.source);
        let mut defining = OpaqueDefinition {
            aliases,
            applications: &mut definition.applications,
            members: &self.scratch.opaque_results,
        };
        Substitute::new(&mut typed.types, terms, graph, definition.source, |_| None)
            .defining_opaque_aliases(&mut defining)
            .apply_reusing(ty, &mut self.scratch.call_substitution)
    }

    pub(super) fn finish_named_opaque_definitions(&mut self) -> Result<()> {
        let Some(definition) = self.named_opaque_definition.take() else {
            return Ok(());
        };
        let source = definition.source;
        let aliases = self.checker.graph.defining_opaque_aliases(source);
        let mut defined = HashSet::default();
        let mut applications: Vec<_> = definition.applications.into_iter().collect();
        applications.sort_unstable_by_key(|&(application, _)| application.index());
        for (application, term) in applications {
            let Shape::Opaque(id, ..) = self.checker.typed.types.get(application) else {
                unreachable!()
            };
            let hidden = self.finish_term(term)?;
            let hidden = self.prove_opaque_result(id, Some(application), hidden, (None, false))?;
            let template = self.named_hidden_template(source, id, application, hidden)?;
            let returns = self
                .checker
                .typed
                .opaque_returns
                .as_mut()
                .ok_or(Missing("opaque return table"))?;
            let declaration = returns.get_mut(id);
            if declaration
                .hidden
                .is_some_and(|previous| previous != template)
            {
                return Err(self
                    .checker
                    .error(source, "opaque alias has conflicting hidden types"));
            }
            declaration.hidden = Some(template);
            defined.insert(id.owner);
        }
        if !aliases.iter().all(|alias| defined.contains(alias)) {
            return Err(self.checker.error(
                source,
                "function does not define its declared opaque aliases",
            ));
        }
        let result = self.finish_term(self.return_type.ok_or(Missing("return type"))?)?;
        self.checker
            .typed
            .opaque_returns
            .as_mut()
            .ok_or(Missing("opaque return table"))?
            .alias_body_results
            .get_or_insert_with(Box::default)
            .insert(definition.owner, result);
        Ok(())
    }

    fn named_hidden_template(
        &mut self,
        source: Site,
        id: OpaqueId,
        application: TypeId,
        hidden: TypeId,
    ) -> Result<TypeId> {
        let crate_data = &self.checker.typed;
        let types = &crate_data.types;
        let Shape::Opaque(_, _, used_regions, used_arguments) = types.get(application) else {
            unreachable!()
        };
        let declared = crate_data
            .opaque_returns
            .as_ref()
            .ok_or(Missing("opaque return table"))?
            .get(id)
            .application;
        let Shape::Opaque(_, _, alias_regions, alias_arguments) = types.get(declared) else {
            unreachable!()
        };
        let argument_error = || {
            self.checker.graph.type_diagnostic(
                source,
                "opaque alias definition requires distinct generic parameters",
            )
        };
        let mut regions = HashMap::default();
        for (&region, &alias) in types
            .region_lists
            .get(used_regions)
            .iter()
            .zip(types.region_lists.get(alias_regions))
        {
            if !matches!(region, Region::Bound { depth: 0, .. })
                || regions.insert(region, alias).is_some()
            {
                return Err(argument_error());
            }
        }
        let mut arguments = HashMap::default();
        for (&argument, &alias) in types
            .arguments
            .get(used_arguments)
            .iter()
            .zip(types.arguments.get(alias_arguments))
        {
            let parameter = match argument {
                Argument::Type(term) => match types.get(term.resolved_type()?) {
                    Shape::Parameter(parameter, _) => parameter,
                    _ => return Err(argument_error()),
                },
                Argument::Const(ConstArgument::Parameter(parameter)) => parameter,
                Argument::Const(_) => return Err(argument_error()),
            };
            if arguments.insert(parameter, alias).is_some() {
                return Err(argument_error());
            }
        }
        let graph = self.checker.graph;
        let types = &mut self.checker.typed.types;
        let unbound = Cell::new(false);
        self.scratch.substitutions.reset();
        let hidden = self
            .scratch
            .substitutions
            .rewrite(types, hidden, 0, &|region, depth| match region {
                Region::Bound {
                    depth: nesting,
                    index,
                } if nesting == depth => {
                    let found = regions.get(&Region::Bound { depth: 0, index });
                    unbound.set(unbound.get() || found.is_none());
                    found.map_or(region, |&alias| shift(alias, depth))
                }
                Region::Pending(_) => {
                    unbound.set(true);
                    region
                }
                _ => region,
            });
        let hidden = Substitute::new(types, &mut self.scratch.terms, graph, source, |parameter| {
            let argument = arguments.get(&parameter).copied();
            unbound.set(unbound.get() || argument.is_none());
            argument
        })
        .apply_reusing(hidden, &mut self.scratch.call_substitution)?;
        if unbound.get() {
            return Err(graph.type_diagnostic(
                source,
                "opaque hidden type captures a parameter outside its alias",
            ));
        }
        self.finish_term(hidden)
    }
}
