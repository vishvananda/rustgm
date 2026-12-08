//! Async outputs use the existing opaque identity and associated equality machinery.
use super::super::{BinderId, Checker, DefId, Error, NodeKey, TypeId, regions};
use crate::syntax::item::ItemKind;

impl Checker<'_> {
    pub(in crate::sema::declarations) fn async_result(
        &mut self,
        key: NodeKey,
        owner: DefId,
        binder: BinderId,
        output: TypeId,
    ) -> Result<TypeId, Error> {
        let ItemKind::Function { flags, .. } = self.item(key)?.kind else {
            return Err(self.error(key, "async result requires its actual function declaration"));
        };
        if !flags.asynchronous {
            return Ok(output);
        }
        if flags.constant {
            return Err(self.error(key, "async functions cannot be const"));
        }
        let roles =
            crate::sema::compiler_items::resumable::signature_roles(self.report, &self.facts)?;
        let captures = self.opaque_captures(
            key,
            owner,
            regions::Context {
                binder: Some(binder),
                position: regions::Position::Output,
            },
            None,
            None,
        )?;
        let captures = self
            .facts
            .types
            .intern_arguments(&captures)
            .map_err(|e| self.error(key, e))?;
        self.facts
            .bind_authored_future(self.report, key, owner, captures, output, roles)
    }
}
