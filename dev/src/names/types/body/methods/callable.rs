use super::{
    Argument, Body, DefId, Kind, List, Namespace, Region, Result, Shape, Site, Syntax, Term, TypeId,
};

impl Body<'_, '_> {
    pub(in crate::names::types::body) fn specialize_associated_item(
        &mut self,
        site: Site,
        method: DefId,
        arguments: &mut [Argument],
    ) -> Result<Term> {
        self.specialize_associated_capture(site, method, arguments, &[], (false, None, false))
    }

    pub(in crate::names::types::body) fn specialize_associated_capture(
        &mut self,
        site: Site,
        method: DefId,
        arguments: &mut [Argument],
        captures: &[Region],
        (defer_bound_capture, result_hint, retain_lifetimes): (bool, Option<Term>, bool),
    ) -> Result<Term> {
        if self.checker.inherited_header_input(method).is_some()
            && matches!(self.checker.syntax(site), Syntax::Qualified(_, Some(_), _))
            && !captures.is_empty()
        {
            return self.specialize_inherited_header_item(site, method, arguments, captures);
        }
        let item = self.open_associated_item(site, method, captures, retain_lifetimes)?;
        self.specialize_open_associated_item(
            site,
            method,
            item,
            arguments,
            (defer_bound_capture, result_hint),
        )
    }

    pub(in crate::names::types::body) fn open_associated_item(
        &mut self,
        site: Site,
        method: DefId,
        captures: &[Region],
        retain_lifetimes: bool,
    ) -> Result<Term> {
        let item = self.checker.typed.definition_type(method)?;
        self.checker.references.insert(site, method);
        self.region_item_with_captures(site, item.into(), captures, retain_lifetimes, None)
    }

    pub(super) fn specialize_open_associated_item(
        &mut self,
        site: Site,
        method: DefId,
        item: Term,
        arguments: &mut [Argument],
        (defer_bound_capture, result_hint): (bool, Option<Term>),
    ) -> Result<Term> {
        if arguments.is_empty() {
            return Ok(item);
        }
        let Some(Shape::Item(_, template, _, regions)) = self.shape(item).1 else {
            unreachable!()
        };
        if self.scratch.trait_work.universal_count != 0
            && self.checker.has_projected_signature(method)
        {
            // A trait object is already the receiver in the caller's
            // scope. Its associated types must keep their original outer
            // lifetimes when we open the method's type arguments.
            let inputs = match arguments {
                [Argument::Type(subject), rest @ ..]
                    if matches!(self.shape(*subject).1, Some(Shape::Object(..))) =>
                {
                    rest
                }
                _ => &mut *arguments,
            };
            self.open_projected_type_captures(site, inputs);
        }
        if let Some(hint) = result_hint
            && let Some(expected) =
                self.inferred_trait_result_capture(method, template, regions, hint)
        {
            self.retain_inferred_trait_result(site, expected);
        }
        let template = template.resolved_type()?;
        let direct = self.direct_callee == Some(site)
            || matches!(
                self.checker.syntax(site),
                Syntax::MethodCall(..) | Syntax::GenericMethodCall(..)
            );
        let defer_projection = self.checker.for_lowir
            && direct
            && self.checker.has_projected_signature(method)
            && matches!(
                self.checker.typed.types.get(template),
                Shape::Function { binders: 1.., .. }
            )
            && {
                let inferred_callable_tuple = self.checker.graph.has_source_sysroot()
                    && matches!(arguments.get(1), Some(Argument::Type(tuple))
                        if self.scratch.terms.find_root(*tuple).concrete().is_none())
                    && self
                        .checker
                        .typed
                        .traits
                        .method_traits
                        .get(&method)
                        .is_some_and(|&(definition, _)| {
                            self.checker.graph.source_call_trait(definition)
                        });
                inferred_callable_tuple
                    || self.checker.has_associated_families()
                        && (!self.checker.early_projected_signature(method)
                            || matches!(arguments.first(), Some(Argument::Type(subject))
                            if self.scratch.terms.root(*subject).concrete()
                                .is_some_and(|ty| self.checker.typed.types.has_regions(ty))))
            };
        let defer_inferred_self = self.checker.for_lowir
            && direct
            && self.checker.has_projected_signature(method)
            && matches!(arguments.first(), Some(Argument::Type(term))
                if self.scratch.terms.find_root(*term).concrete().is_none());
        // Even a declaration with no written regions can receive a type
        // carrying the caller's regions. Open the invocation scope before
        // an unresolved operand is used by a signature projection.
        let defer_inferred_input = self.checker.for_lowir
            && !self.checker.inspect_traits
            && direct
            && self.checker.graph.has_source_sysroot()
            && self.checker.has_projected_signature(method)
            && arguments.iter().skip(1).any(|argument| {
                matches!(*argument, Argument::Type(term)
                if self.scratch.terms.find_root(term).concrete().is_none())
            });
        let defer_projection = defer_projection || defer_inferred_self || defer_inferred_input;
        let signature = if defer_projection {
            // A direct call can check these applications after opening its
            // shared signature binder. Inferred inputs are determined by
            // operands in the caller's scope.
            template.into()
        } else {
            self.specialize_function_signature(
                site,
                method,
                template,
                arguments,
                (defer_bound_capture, List::EMPTY),
            )?
        };
        let item = self.record_specialized_associated_item(
            site,
            method,
            (signature, template),
            regions,
            arguments,
        );
        if defer_projection {
            self.scratch
                .unopened_projected_items
                .get_or_insert_with(Box::default)
                .insert(item);
        }
        Ok(item)
    }

    pub(in crate::names::types::body) fn record_specialized_associated_item(
        &mut self,
        site: Site,
        method: DefId,
        (signature, template): (Term, TypeId),
        regions: List,
        arguments: &[Argument],
    ) -> Term {
        let item = self
            .scratch
            .terms
            .item(method, signature, regions, arguments);
        if self.direct_callee != Some(site)
            && !matches!(
                self.checker.syntax(site),
                Syntax::MethodCall(..) | Syntax::GenericMethodCall(..)
            )
        {
            self.scratch.trait_work.retain_projected_item(site, item);
        }
        self.scratch.template_signatures.insert(item, template);
        self.scratch.generic_items.push((site, item));
        item
    }

    pub(in crate::names::types::body) fn ensure_nominal_constructor(
        &mut self,
        site: Site,
        def: DefId,
        nominal: u32,
    ) -> Result<Option<DefId>> {
        if let Some(constructor) =
            self.checker.typed.aggregates.nominals[nominal as usize].constructor
        {
            return Ok(Some(constructor));
        }
        let data = &self.checker.typed.aggregates.nominals[nominal as usize];
        if data.is_enum || data.is_union || self.checker.graph.def(def).site.is_some() {
            return Ok(None);
        }
        let variant = &self.checker.typed.aggregates.variants[data.variants.start as usize];
        if matches!(variant.form, crate::syntax::items::Shape::Record) {
            return Ok(None);
        }
        let Some(metadata) = self.checker.graph.metadata.as_deref() else {
            return Ok(None);
        };
        let Some((krate, _)) = metadata.locate(def) else {
            return Ok(None);
        };
        let artifact = &metadata.artifacts()[krate];
        let name = self.checker.graph.def(def).name;
        let candidates: Vec<_> = (0..artifact.definitions.len())
            .map(|ordinal| artifact.def(ordinal))
            .filter(|&candidate| {
                let header = self.checker.graph.def(candidate);
                header.kind == Kind::Constructor
                    && header.namespace == Namespace::Value
                    && header.name == name
            })
            .collect();
        for candidate in candidates {
            self.checker.demand_imported_declaration(candidate, site)?;
            if let Some(constructor) =
                self.checker.typed.aggregates.nominals[nominal as usize].constructor
            {
                return Ok(Some(constructor));
            }
        }
        Ok(None)
    }
}
