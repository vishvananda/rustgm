use super::{Checker, DefId, Result, Selection, Shape, Site, TypeId};
use crate::names::source_bindings::Role;

impl Selection {
    pub(super) fn prepare_tuple_clone(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        index: usize,
    ) -> Result<()> {
        let instance = &self.instances.bodies[index];
        let method = instance.def;
        if checker.graph.role(Role::CloneFn) != Some(method) {
            return Ok(());
        }
        let symbol = instance.symbol;
        let types = &checker.typed.types;
        let Shape::Function { result, .. } = types.get(instance.signature) else {
            unreachable!()
        };
        let Some((_, fields)) = types.tuple_storage(types.callable_storage(result)) else {
            return Ok(());
        };
        let count = types.lists.get(fields).len();
        self.storage.charge(
            size_of::<(DefId, Box<[TypeId]>)>() + std::mem::size_of_val(types.lists.get(fields)),
            checker,
            site,
        )?;
        let mut calls = Vec::with_capacity(count);
        let parent_depth = self.work.len();
        for index in 0..count {
            let field = checker.typed.types.lists.get(fields)[index];
            let item = checker.source_clone_item(site, field, &mut self.terms)?;
            let Shape::Item(_, _, arguments, _) = checker.typed.types.get(item) else {
                unreachable!()
            };
            self.select_callable(checker, site, None, item, method, arguments)?;
            if index + 1 != count {
                self.visit_dependencies(checker, parent_depth)?;
            }
            calls.push(item);
        }
        self.instances
            .tuple_clone_calls
            .get_or_insert_with(Box::default)
            .insert(symbol, calls.into_boxed_slice());
        Ok(())
    }
}
