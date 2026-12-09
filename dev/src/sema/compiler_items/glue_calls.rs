//! Selected helper data is separate from checked body and caller authority.
use crate::{
    resolve::{body_origin::BodyOrigin, model::DefId},
    sema::model::Declarations,
    support::bindings::LangItem,
    types::{Kind, TypeId, arguments::Argument, callable::Convention, instance::Instance},
};
#[cfg(test)]
#[path = "../../../tests/invariants/glue_registration.rs"]
mod tests;

#[derive(Clone, Copy)]
pub(crate) struct DropGlueSelection {
    pub definition: DefId,
    pub instance: Instance,
    pub signature: TypeId,
    pub element: TypeId,
    pub source: BodyOrigin,
    pub empty_registry: bool,
}

/// A denial boundary, independent of cold/warm body cache state.
pub(crate) fn check_const_drop_glue(
    facts: &Declarations,
    instance: Instance,
) -> Result<(), &'static str> {
    check_const_async_glue(facts, instance)?;
    if matches!(facts.types.kind(instance.ty()), Some(Kind::FunctionItem { item, .. })
        if super::drop_glue_member(facts, DefId(item.0))?)
    {
        return Err("source drop glue requires its actual reached const caller");
    }
    Ok(())
}

pub(crate) fn check_const_async_glue(
    facts: &Declarations,
    instance: Instance,
) -> Result<(), &'static str> {
    if let Some(Kind::FunctionItem { item, .. }) = facts.types.kind(instance.ty())
        && let Some(catalog) = facts.source_bindings.as_deref()
        && catalog
            .language(LangItem::AsyncDropInPlace)
            .is_some_and(|declaration| declaration.definition.0 == item.0)
    {
        catalog.validated_language(LangItem::AsyncDropInPlace)?;
        return Err("compiler-owned async destruction constant execution is not implemented");
    }
    Ok(())
}

impl DropGlueSelection {
    pub(crate) fn check_const_input(self, types: &crate::types::Store) -> Result<(), &'static str> {
        if !supports_const_pointee(types, self.element)
            || types.needs_region_context(self.element) != Some(false)
        {
            return Err("constant explicit drop glue requires a closed sized pointee or slice");
        }
        let (_, region) = self.const_input(types, self.signature, 1)?;
        if region.bound_parts() != Some((0, 0)) {
            return Err("constant drop glue changed its actual late-bound mutable reference");
        }
        Ok(())
    }

    pub(crate) fn const_input(
        self,
        types: &crate::types::Store,
        signature: TypeId,
        binders: u32,
    ) -> Result<(TypeId, crate::types::RegionId), &'static str> {
        let Some(Kind::Function {
            parameters,
            result: TypeId::UNIT,
            unsafe_: true,
            convention: Convention::RUST,
            bound_regions,
        }) = types.kind(signature)
        else {
            return Err("constant drop glue lost its unsafe Rust Unit signature");
        };
        let Some([receiver]) = types.list(parameters) else {
            return Err("constant drop glue lost its single receiver");
        };
        match types.kind(*receiver) {
            Some(Kind::Reference {
                mutable: true,
                referent,
                region,
            }) if referent == self.element && bound_regions == binders => Ok((*receiver, region)),
            _ => Err("constant drop glue changed its checked receiver"),
        }
    }
}

pub(crate) fn supports_const_pointee(types: &crate::types::Store, ty: TypeId) -> bool {
    types.is_sized(ty) == Some(true)
        || matches!(types.kind(ty), Some(Kind::Slice(element)) if types.is_sized(element) == Some(true))
}

pub(crate) fn const_pointee_metadata(
    types: &crate::types::Store,
    ty: TypeId,
    metadata: Option<crate::sema::values::Metadata>,
) -> bool {
    match metadata {
        None => types.is_sized(ty) == Some(true),
        Some(crate::sema::values::Metadata::Length(_)) => matches!(
            types.kind(ty), Some(Kind::Slice(element)) if types.is_sized(element) == Some(true)
        ),
        Some(crate::sema::values::Metadata::Object { .. }) => false,
    }
}

pub(crate) fn source_drop_glue(
    facts: &Declarations,
    instance: Instance,
) -> Result<Option<DropGlueSelection>, &'static str> {
    let Some(Kind::FunctionItem {
        item,
        arguments,
        signature,
    }) = facts.types.kind(instance.ty())
    else {
        return Ok(None);
    };
    let definition = DefId(item.0);
    if !super::drop_glue_member(facts, definition)? {
        return Ok(None);
    }
    facts
        .source_bindings
        .as_deref()
        .ok_or("source drop glue catalog disappeared")?
        .require_needs_drop_roles()?;
    let mut arguments = facts
        .types
        .arguments(arguments)
        .ok_or("source drop glue arguments are malformed")?;
    let Some(Argument::Type(element)) = arguments.next() else {
        return Err("source drop glue requires its selected type argument");
    };
    if arguments.next().is_some()
        || facts.types.contains_parameters(element) != Some(false)
        || facts.types.contains_projections(element) != Some(false)
    {
        return Err("source drop glue requires a closed normalized type argument");
    }
    let function = facts
        .declaration_header(definition)?
        .ok_or("source drop glue declaration is missing")?;
    Ok(Some(DropGlueSelection {
        definition,
        instance,
        signature,
        element,
        source: function
            .body
            .ok_or("source drop glue requires its checked original body")?,
        empty_registry: facts.destructors.implementations().is_empty(),
    }))
}
