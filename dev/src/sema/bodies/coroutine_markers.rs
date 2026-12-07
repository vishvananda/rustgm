//! Only a checked source marker can classify a closure as a coroutine.
use crate::{
    resolve::{
        bindings::{AttributePositionCache, FeatureName},
        expansion::{MacroAllowanceSession, Report},
        package::Error,
        unit::NodeKey,
    },
    sema::{header_attributes, model::Declarations},
    syntax::{
        ast::Kind,
        attribute::{Attribute, Input, Style},
    },
};

pub(in crate::sema) fn retain<'unit>(
    report: &'unit Report,
    facts: &mut Declarations,
    (owner, declaration): (NodeKey, NodeKey),
    attribute: Attribute,
    allowances: &mut MacroAllowanceSession<'_>,
    positions: &mut AttributePositionCache<'unit>,
) -> Result<(), Error> {
    let error = |message| Error::at(declaration.file, attribute.span.start, message);
    if attribute.input != Input::Empty
        || attribute.unsafe_wrapper
        || attribute.style != Style::Outer
    {
        return Err(error("malformed coroutine attribute input"));
    }
    header_attributes::reserve_source_contracts(facts, 1, 0)?;
    let unit = report.package.unit(declaration.file);
    let mut target = declaration.node;
    if let Kind::Statement { value, .. } = unit.configured.ast.node(target).kind {
        target = value;
    }
    if !matches!(unit.configured.ast.node(target).kind, Kind::Closure { .. }) {
        return Err(error("coroutine attribute requires a closure"));
    }
    if !report.package.requested_coroutines().map_err(error)?
        && !allowances.allows_at(
            declaration.file,
            attribute.span,
            &FeatureName::new("coroutines").map_err(error)?,
        )?
    {
        return Err(error("coroutine attribute requires coroutines"));
    }
    if !report
        .package
        .requested_expression_attributes()
        .map_err(error)?
        && !allowances.allows_at(
            declaration.file,
            attribute.span,
            &FeatureName::new("stmt_expr_attributes").map_err(error)?,
        )?
    {
        let positions = positions.for_unit(unit, declaration.file, |work, bytes| {
            header_attributes::reserve_source_contracts(facts, work, bytes)
        })?;
        if positions
            .requires_expression_feature(unit, owner.node)
            .map_err(error)?
        {
            return Err(error(
                "source expression attributes require stmt_expr_attributes",
            ));
        }
    }
    facts
        .nested_outputs
        .get_or_insert_with(Box::default)
        .retain_coroutine_marker(NodeKey {
            node: target,
            ..declaration
        })
        .map_err(error)
}
