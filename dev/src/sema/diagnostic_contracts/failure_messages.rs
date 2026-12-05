//! Format directives from the implementation or type selected by a failed check.
use super::{Contracts, Declarations, DefId, NodeKey, Report, typed_format::Formatter};
use crate::{
    resolve::rewording::Diagnostic,
    types::{GenericArgs, Kind, TypeId, arguments::Argument, parameters::predicates::Predicate},
};

impl Declarations {
    pub(in crate::sema) fn const_impl_diagnostic(
        &self,
        report: &Report,
        owner: DefId,
        predicate: Predicate,
        fallback: &str,
    ) -> Option<String> {
        let implementation = self.generics.implementations.as_ref()?.header(owner)?;
        let (application, effect) = implementation.predicate.bound.trait_parts()?;
        if effect != crate::support::constness::Constness::Ordinary {
            return None;
        }
        let key = implementation.source?;
        let trait_ = self.types.trait_application(application)?.item;
        let (goal, _) = predicate.bound.trait_parts()?;
        let goal = self.types.trait_application(goal)?;
        if goal.item != trait_ {
            return None;
        }
        let inputs = Inputs {
            facts: self,
            report,
            owner: DefId(trait_.0),
            arguments: goal.arguments,
            subject: Some(predicate.ty),
        };
        inputs.render(Diagnostic::Const, key, fallback)
    }

    pub(crate) fn moved_value_diagnostic(
        &self,
        report: &Report,
        ty: TypeId,
        fallback: &str,
    ) -> Option<String> {
        let Kind::Adt(item, arguments) = self.types.kind(ty)? else {
            return None;
        };
        let owner = DefId(item.0);
        let key = report.resolution.definitions.get(owner.0 as usize)?.node?;
        let inputs = Inputs {
            facts: self,
            report,
            owner,
            arguments,
            subject: None,
        };
        inputs.render(Diagnostic::Move, key, fallback)
    }
}

struct Inputs<'a> {
    facts: &'a Declarations,
    report: &'a Report,
    owner: DefId,
    arguments: GenericArgs,
    subject: Option<TypeId>,
}

impl Inputs<'_> {
    fn render(&self, directive: Diagnostic, key: NodeKey, fallback: &str) -> Option<String> {
        let budget = Contracts::default();
        let mut formatter = Formatter::new(self.facts, self.report, &budget);
        let name = self.name(self.owner)?;
        directive
            .render(
                &self.report.package,
                key,
                fallback,
                |argument| match argument {
                    "This" if directive == Diagnostic::Move => Some(name.to_owned()),
                    "Self" => match self.subject {
                        Some(ty) => formatter.ty(ty).ok().map(str::to_owned),
                        None => Some(name.to_owned()),
                    },
                    parameter => self.generic(parameter, &mut formatter, &budget),
                },
            )
            .ok()
            .flatten()
    }

    fn name(&self, definition: DefId) -> Option<&str> {
        let definition = self
            .report
            .resolution
            .definitions
            .get(definition.0 as usize)?;
        Some(self.report.package.names.get(definition.name))
    }

    fn generic(
        &self,
        name: &str,
        formatter: &mut Formatter<'_>,
        budget: &Contracts,
    ) -> Option<String> {
        let parameters = self.facts.generics.parameters.get(&self.owner)?;
        budget.charge(parameters.len(), 0).ok()?;
        let index = parameters
            .iter()
            .position(|parameter| self.name(parameter.binding) == Some(name))?;
        let Argument::Type(ty) = self.facts.types.arguments(self.arguments)?.nth(index)? else {
            return None;
        };
        formatter.ty(ty).ok().map(str::to_owned)
    }
}
