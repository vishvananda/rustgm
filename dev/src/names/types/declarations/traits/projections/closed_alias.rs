use super::{
    Annotation, Argument, DefId, Missing, ProjectionSubstitution, Region, Result, Shape, Site,
    Term, TypeId,
};

impl Annotation<'_, '_> {
    pub(in crate::names::types::declarations) fn retains_closed_callable_alias(
        &self,
        def: DefId,
        ty: TypeId,
        lifetimes: &[Site],
        arguments: &[Argument],
        arity: usize,
    ) -> bool {
        let types = &self.checker.typed.types;
        self.local
            && self.checker.inspect_traits
            && self.local_projections.is_some()
            && arguments.len() == arity
            && self.checker.generics.projection_aliases.contains(&def)
            && matches!(types.get(ty), Shape::Function { binders: 0, .. })
            && lifetimes.iter().any(|&site| self.checker.name(site) == "_")
            && arguments.iter().all(|argument| match *argument {
                Argument::Type(ty) => ty.concrete().is_some_and(|ty| !types.has_parameters(ty)),
                Argument::Const(value) if value.is_closed() => true,
                Argument::Const(_) => false,
            })
    }

    pub(in crate::names::types::declarations) fn apply_closed_callable_alias(
        &mut self,
        site: Site,
        def: DefId,
        ty: TypeId,
        lifetimes: &[Region],
        arguments: &[Argument],
    ) -> Result<Term> {
        let mut scratch = self
            .local_projections
            .as_deref_mut()
            .ok_or(Missing("local projections"))?
            .applied_alias_substitution
            .take()
            .unwrap_or_default();
        let result = (|| {
            let original =
                self.substitute_callable_alias(site, def, ty, lifetimes, arguments, &mut scratch)?;
            self.apply_projected_type(
                site,
                def,
                original,
                &[],
                &[],
                ProjectionSubstitution::AppliedCallableAlias(original),
                Some(&mut scratch),
            )
        })();
        self.local_projections
            .as_deref_mut()
            .ok_or(Missing("local projections"))?
            .applied_alias_substitution = Some(scratch);
        result
    }
}
