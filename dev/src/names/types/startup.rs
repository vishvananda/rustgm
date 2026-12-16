use super::declarations::generics::Argument;
use super::declarations::traits::{Application, Assumptions, TraitProof};
use super::store::List;
use super::terms::Terms;
use super::{Checker, DefId, Graph, Result, Site, TypeId, regions};
use crate::names::source_bindings::Role;

#[derive(Clone, Copy)]
pub(super) struct Startup {
    pub(super) main: DefId,
    pub(super) symbol: DefId,
    pub(super) signature: TypeId,
}

impl Graph {
    pub(super) fn start_role(&self) -> Option<DefId> {
        let start = self.role(Role::Start)?;
        let core = self.implicit_source_provider()?;
        if self.implicit_standard_library() {
            self.metadata.as_deref()?.standard_library(core)?;
            Some(start)
        } else {
            None
        }
    }
}

impl Checker<'_> {
    pub(super) fn executable_start(&self) -> Option<DefId> {
        if self.for_lowir
            && !self.graph.modules.no_main
            && self.library.is_none_or(|library| library.executable)
        {
            self.graph.start_role()
        } else {
            None
        }
    }

    pub(super) fn start_arguments(&mut self) -> Result<(DefId, List, Site)> {
        let (main, result, source) = self
            .typed
            .executable_main(self.graph, self.graph.main_binding())?;
        let termination = self.graph.role(Role::Termination).ok_or_else(|| {
            self.error(source, "std entry requires the termination language item")
        })?;
        let mut regions = regions::Proof::default();
        let goal = Application {
            definition: termination,
            subject: result,
            lifetimes: List::EMPTY,
            arguments: List::EMPTY,
        };
        if !TraitProof::default().prove_application(
            self,
            source,
            &mut Terms::default(),
            &Assumptions::default(),
            goal,
            &mut regions,
        )? {
            return Err(self.error(source, "main's return type must implement Termination"));
        }
        regions.require_static_type(&self.typed, self.graph, source, (result, 0), false)?;
        regions.check(self.graph, source)?;
        let result = self
            .typed
            .opaque_returns
            .as_ref()
            .and_then(|returns| returns.body_result(main))
            .unwrap_or(result);
        Ok((
            main,
            self.typed
                .types
                .arguments
                .intern(&[Argument::Type(result.into())]),
            source,
        ))
    }
}
