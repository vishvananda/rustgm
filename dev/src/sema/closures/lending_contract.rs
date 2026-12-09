//! An authored closure's body Output and the call's future are different types.
use super::{Body, ClosureId};
use crate::{
    resolve::{expansion::Report, package::Error},
    sema::{compiler_items, model::Declarations},
    types::{Kind, RegionId, TypeId, arguments::Argument},
};

impl Declarations {
    /// Publish only the source Future and Output contract. Storage, lifetime
    /// opening for one call, and executable deferred-body proof come later.
    pub(in crate::sema) fn declare_lending_result(
        &mut self,
        report: &Report,
        closure: Body,
    ) -> Result<(), Error> {
        let Some(owner) = closure.deferred else {
            return Ok(());
        };
        if self.source_bindings.is_none() {
            return Ok(());
        }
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
            || report.resolution.scopes[actual.scope.0 as usize].declaration
                != crate::resolve::model::ScopeDeclaration::AsyncClosure(owner)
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
        self.bind_authored_future(report, closure.source, owner, captures, output, roles)?;
        Ok(())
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

    /// This is the uninstantiated closure's own nominal result, not the result
    /// of calling it with a particular receiver borrow.
    pub(crate) fn declared_lending_result(&self, closure: ClosureId) -> Option<TypeId> {
        let owner = self.closures.identity(closure)?.deferred?;
        let [identity] = self.opaques.owners.get(&owner)?.as_slice() else {
            return None;
        };
        let declaration = self.opaques.declarations.get(identity)?;
        (declaration.owner == owner).then_some(declaration.application)
    }
}
