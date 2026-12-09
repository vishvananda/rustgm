//! Select the authentic const formatting body without executing the runtime role.
use super::{Declarations, DefId, LangItem, Report, format_arguments};
use crate::{
    resolve::body_origin::BodyOrigin,
    types::{
        GenericArgs, Kind, Store, TypeId, arguments::Argument, callable::Convention,
        instance::Instance,
    },
};

pub(crate) struct Selection {
    pub definition: DefId,
    pub replacement: Instance,
    signature: TypeId,
    arguments: DefId,
}
impl Selection {
    /// The reached call holds an already-opened late Arguments lifetime.
    pub(crate) fn opened_input(
        &self,
        store: &Store,
        actual: TypeId,
        public: TypeId,
    ) -> Option<TypeId> {
        let Some(Kind::Function {
            bound_regions,
            parameters,
            result: TypeId::NEVER,
            unsafe_: false,
            convention: Convention::RUST,
        }) = store.kind(actual)
        else {
            return None;
        };
        let &[parameter] = store.list(parameters)? else {
            return None;
        };
        let Some(Kind::Adt(item, arguments)) = store.kind(parameter) else {
            return None;
        };
        let mut regions = store.arguments(arguments)?;
        let (Some(Argument::Lifetime(region)), None) = (regions.next(), regions.next()) else {
            return None;
        };
        (public == self.signature
            && item.0 == self.arguments.0
            && ((bound_regions == 0 && region.bound_parts().is_none()) || actual == public))
            .then_some(parameter)
    }
}

/// Const evaluation enters the pinned core replacement body with the same
/// evaluated Arguments as the checked runtime call.
pub(crate) fn const_format_redirect(
    report: &Report,
    facts: &Declarations,
    target: Instance,
    origin: BodyOrigin,
) -> Result<Option<Selection>, &'static str> {
    let Some(catalog) = facts.source_bindings.as_deref() else {
        return Ok(None);
    };
    let Some(Kind::FunctionItem {
        item,
        signature,
        arguments: GenericArgs::EMPTY,
    }) = facts.types.kind(target.ty())
    else {
        return Ok(None);
    };
    let definition = DefId(item.0);
    if !catalog
        .role(LangItem::PanicFmt)?
        .is_some_and(|role| role.definition == definition)
    {
        return Ok(None);
    }
    if origin.source().is_none() {
        return Err("const formatting panic requires its actual reached caller");
    }
    catalog.require_provider_report(report)?;
    let runtime = catalog
        .validated_role(LangItem::PanicFmt)?
        .ok_or("const formatting panic lost its actual runtime role")?;
    let constant = catalog
        .validated_role(LangItem::ConstPanicFmt)?
        .ok_or("const formatting panic lacks the original replacement body")?;
    let runtime_header = facts
        .declaration_header(definition)?
        .ok_or("const formatting panic lost its checked runtime header")?;
    let const_header = facts
        .declaration_header(constant.definition)?
        .ok_or("const formatting panic lacks the checked replacement header")?;
    if runtime.origin != runtime_header.declaration
        || constant.origin != const_header.declaration
        || runtime.definition != definition
        || constant.definition == definition
        || runtime_header.body.is_none()
        || const_header.body.is_none()
        || runtime_header.signature != signature
        || const_header.signature != signature
    {
        return Err("const formatting panic changed its actual body or Arguments signature");
    }
    catalog.check_const_call(constant.definition)?;
    let callable = facts
        .definitions
        .get(constant.definition.0 as usize)
        .copied()
        .flatten()
        .ok_or("const formatting panic lost the actual replacement callable")?;
    if !matches!(facts.types.kind(callable), Some(Kind::FunctionItem { item, signature: selected, arguments: GenericArgs::EMPTY }) if item.0 == constant.definition.0 && selected == signature)
    {
        return Err("const formatting panic changed the checked replacement callable");
    }
    let arguments = format_arguments(facts, LangItem::PanicFmt)?
        .ok_or("const formatting panic lost its actual Arguments declaration")?;
    Ok(Some(Selection {
        definition,
        replacement: Instance::new(&facts.types, callable)?,
        signature,
        arguments,
    }))
}
