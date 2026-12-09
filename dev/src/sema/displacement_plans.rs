//! Storage paths retain exact source selections and ordinary offset callables.
use crate::{
    resolve::{
        expansion::Report,
        model::{DefId, DefKind, ItemContext, Namespace},
        package::Error,
        unit::NodeKey,
    },
    sema::{
        bodies::SourceCallUse,
        iteration::Call,
        members::{FieldId, Name, Selection, VariantId},
        model::Declarations,
    },
    syntax::{
        ast::{Kind, NodeId},
        token_tree::Span,
    },
    types::{ItemId, Kind as Type, TypeId},
};

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Plan {
    pub node: NodeKey,
    pub source_use: SourceCallUse,
    pub steps: std::sync::Arc<[Step]>,
    pub module: crate::resolve::package::ModuleId,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Step {
    pub container: TypeId,
    pub selected: Selection,
    pub field_ty: TypeId,
    pub call: Call,
}

impl Step {
    pub(crate) fn coordinates(self, facts: &Declarations) -> Option<[u32; 2]> {
        match self.selected {
            Selection::Nominal(field) => {
                let member = facts.members.identity(field)?;
                Some([member.variant, member.field])
            }
            Selection::Tuple(index) => Some([0, index]),
        }
    }
}

pub(crate) type Component = (NodeId, Span);

/// The syntax visitor reads the outside first. Pay each temporary row before
/// allocation and read the finished path from its actual source root.
pub(crate) fn components(
    report: &Report,
    facts: &Declarations,
    key: NodeKey,
    fields: NodeId,
) -> Result<impl Iterator<Item = Component> + use<>, Error> {
    let mut parts = Vec::new();
    let ast = &report.package.unit(key.file).configured.ast;
    crate::syntax::offset_fields::visit(ast, fields, |node, span| {
        let growth =
            crate::support::retained::Growth::vector::<Component>(parts.len(), parts.capacity(), 1);
        super::header_attributes::charge_source_retention(facts, growth.work + 1, growth.bytes)
            .map_err(|_| {
                crate::syntax::token_tree::error(span.start, "offset field work budget exceeded")
            })?;
        parts.push((node, span));
        Ok(())
    })
    .map_err(|error| Error::at(key.file, error.offset, error.message))?;
    Ok(parts.into_iter().rev())
}

pub(crate) fn nominal_member(
    report: &Report,
    facts: &Declarations,
    key: NodeKey,
    owner: ItemId,
    part: Component,
    rest: &mut impl Iterator<Item = Component>,
    module: crate::resolve::package::ModuleId,
) -> Result<(VariantId, Span), Error> {
    let error = |message| Declarations::error(report, key, message);
    let definition = report
        .resolution
        .definitions
        .get(owner.0 as usize)
        .ok_or_else(|| error("offset owner lost its checked source definition"))?;
    if definition.kind == DefKind::Enum {
        let (_, field) = rest
            .next()
            .ok_or_else(|| error("enum offset requires a variant and field"))?;
        return Ok((variant(report, facts, key, owner, part, module)?, field));
    }
    let [variant] = facts.members.variants(owner) else {
        return Err(error("offset container has no unique storage variant"));
    };
    Ok((*variant, part.1))
}

fn variant(
    report: &Report,
    facts: &Declarations,
    key: NodeKey,
    owner: ItemId,
    part: (NodeId, Span),
    module: crate::resolve::package::ModuleId,
) -> Result<VariantId, Error> {
    let error = |message| Declarations::error(report, key, message);
    if !report.package.requested_offset_of_enum().map_err(error)? {
        return Err(error(
            "enum offset requires the crate's offset_of_enum feature",
        ));
    }
    super::header_attributes::charge_source_contract_query(facts, 4)?;
    let ast = &report.package.unit(key.file).configured.ast;
    let name_node = match ast.node(part.0).kind {
        Kind::Path {
            absolute: false,
            segments,
        } => match ast.list(segments) {
            [name] => *name,
            _ => return Err(error("offset variant must be unqualified")),
        },
        Kind::Name(..) => part.0,
        _ => return Err(error("offset variant requires its actual name")),
    };
    let Kind::Name(span, parsed) = ast.node(name_node).kind else {
        return Err(error("offset variant has no actual source name"));
    };
    if span != part.1 {
        return Err(error("offset variant source name changed"));
    }
    let spelling = report
        .package
        .unit(key.file)
        .spelling(span)
        .map_err(|e| error(e.message))?;
    let name = report
        .package
        .names
        .lookup_paid(spelling, &mut |growth| {
            super::header_attributes::charge_source_retention(facts, growth.work, growth.bytes)
                .map_err(|_| "offset variant name budget exhausted")
        })
        .map_err(error)?
        .ok_or_else(|| error("unknown offset enum variant"))?;
    if parsed.is_some_and(|parsed| parsed != name) {
        return Err(error("offset variant changed its canonical source name"));
    }
    let definition = report
        .resolution
        .definitions
        .get(owner.0 as usize)
        .ok_or_else(|| error("offset nominal owner disappeared"))?;
    let scope = definition
        .members
        .ok_or_else(|| error("offset enum has no member scope"))?;
    let context = report.package.item_context(key.file, span.start)?;
    let adjusted = report
        .adjust_item(DefId(owner.0), context, module)
        .map_err(error)?;
    let binding = report
        .resolution
        .bindings
        .get_key((scope, name, Namespace::Type, adjusted.context))
        .filter(|binding| !binding.ambiguous)
        .ok_or_else(|| error("unknown offset enum variant"))?;
    let definition = &report.resolution.definitions[binding.target.0 as usize];
    let variant = definition
        .node
        .and_then(|node| facts.members.at_node(node))
        .ok_or_else(|| error("offset variant has no actual typed member"))?;
    if definition.kind != DefKind::Variant
        || facts
            .members
            .variants
            .get(variant.0 as usize)
            .is_none_or(|v| v.owner != owner)
    {
        return Err(error("offset variant belongs to another nominal owner"));
    }
    Ok(variant)
}

/// Reauthenticate actual source and selection before the CFG emits an intrinsic call.
pub(crate) fn checked<'a>(
    report: &Report,
    facts: &'a Declarations,
    owner: NodeKey,
    node: NodeKey,
    id: super::bodies::OffsetPlanId,
) -> Result<&'a Plan, Error> {
    let error = |message| Declarations::error(report, node, message);
    super::header_attributes::charge_source_contract_query(facts, 8)?;
    let plan = id.current(facts, owner, node).map_err(error)?;
    validate(report, facts, plan)?;
    Ok(plan)
}

pub(crate) fn validate(report: &Report, facts: &Declarations, plan: &Plan) -> Result<(), Error> {
    let node = plan.node;
    let error = |message| Declarations::error(report, node, message);
    crate::resolve::require_offset(report, node)?;
    let ast = &report.package.unit(node.file).configured.ast;
    let Kind::OffsetOf {
        container, fields, ..
    } = ast.node(node.node).kind
    else {
        return Err(error("offset source operation changed"));
    };
    let mut receiver = facts
        .node(NodeKey {
            node: container,
            ..node
        })
        .and_then(|fact| fact.ty);
    check_owner(report, facts, plan)?;
    let mut path = components(report, facts, node, fields)?;
    for step in plan.steps.iter().copied() {
        let component = path
            .next()
            .ok_or_else(|| error("offset plan exceeds its actual source path"))?;
        if receiver != Some(step.container) {
            return Err(error(
                "offset container differs from its actual typed source",
            ));
        }
        match (step.selected, facts.types.kind(step.container)) {
            (Selection::Nominal(field), Some(Type::Adt(item, _))) => {
                let (variant, span) =
                    nominal_member(report, facts, node, item, component, &mut path, plan.module)?;
                check_coordinates(facts, item, field, variant).map_err(error)?;
                check_field(report, facts, plan, field, variant, span)?;
            }
            (Selection::Tuple(index), Some(Type::Tuple(fields))) => {
                let spelling = report
                    .package
                    .unit(node.file)
                    .spelling(component.1)
                    .map_err(|e| error(e.message))?;
                super::header_attributes::charge_source_contract_query(
                    facts,
                    spelling.len().saturating_add(1),
                )?;
                if !exact_index(spelling, index)
                    || facts
                        .types
                        .list(fields)
                        .and_then(|fields| fields.get(index as usize))
                        != Some(&step.field_ty)
                {
                    return Err(error(
                        "offset tuple field differs from its typed source index",
                    ));
                }
            }
            _ => {
                return Err(error(
                    "offset container must be a nominal or tuple type without autoderef",
                ));
            }
        }
        let catalog = facts
            .source_bindings
            .as_deref()
            .ok_or_else(|| error("offset source catalog disappeared"))?;
        catalog
            .require_offset_callable(report, facts, step.call.callable, step.container)
            .map_err(error)?;
        if !matches!(facts.types.kind(step.call.callable), Some(Type::FunctionItem { signature, .. }) if signature == step.call.signature)
        {
            return Err(error("offset callable signature changed"));
        }
        receiver = Some(step.field_ty);
    }
    if plan.steps.is_empty() || path.next().is_some() {
        return Err(error("offset plan does not consume its actual source path"));
    }
    Ok(())
}

fn check_coordinates(
    facts: &Declarations,
    item: ItemId,
    field: FieldId,
    selected_variant: VariantId,
) -> Result<(), &'static str> {
    let identity = facts
        .members
        .identity(field)
        .ok_or("offset field identity disappeared")?;
    if identity.owner.0 != item.0 || facts.members.variant(field) != Some(selected_variant) {
        return Err("offset field belongs to another nominal owner or variant");
    }
    let variant = facts
        .members
        .variants
        .get(selected_variant.0 as usize)
        .ok_or("offset storage variant disappeared")?;
    if facts
        .members
        .variants(variant.owner)
        .get(identity.variant as usize)
        != Some(&selected_variant)
        || variant.start.checked_add(identity.field) != Some(field.0)
        || field.0 >= variant.end
    {
        return Err("offset member coordinates differ from their actual typed lists");
    }
    Ok(())
}

fn exact_index(spelling: &str, index: u32) -> bool {
    spelling.parse::<u32>() == Ok(index)
        && (spelling.len() == 1 || !spelling.starts_with('0'))
        && spelling.bytes().all(|byte| byte.is_ascii_digit())
}

fn check_owner(report: &Report, facts: &Declarations, plan: &Plan) -> Result<(), Error> {
    let error = |message| Declarations::error(report, plan.node, message);
    let owner = plan.source_use.owner(facts).map_err(error)?;
    let scope = report
        .resolution
        .node_scopes
        .get(&(plan.module, owner.node))
        .and_then(|scope| report.resolution.scopes.get(scope.0 as usize));
    if owner.file != plan.node.file || scope.is_none_or(|scope| scope.module != plan.module) {
        return Err(error(
            "offset plan changed its actual source body or module",
        ));
    }
    Ok(())
}
fn check_field(
    report: &Report,
    facts: &Declarations,
    plan: &Plan,
    selected_field: FieldId,
    selected_variant: VariantId,
    span: Span,
) -> Result<(), Error> {
    let node = plan.node;
    let error = |message| Declarations::error(report, node, message);
    let field = facts
        .members
        .fields
        .get(selected_field.0 as usize)
        .ok_or_else(|| error("offset field disappeared"))?;
    let spelling = report
        .package
        .unit(node.file)
        .spelling(span)
        .map_err(|e| error(e.message))?;
    super::header_attributes::charge_source_contract_query(
        facts,
        spelling.len().saturating_add(1),
    )?;
    let name_matches = match field.name {
        Name::Named(name) => {
            let spelling = spelling.strip_prefix("r#").unwrap_or(spelling);
            if spelling.is_ascii() {
                facts.members.names.get(name) == spelling
            } else {
                let normalized =
                    crate::support::names::Names::normalize_paid(spelling, &mut |growth| {
                        super::header_attributes::charge_source_retention(
                            facts,
                            growth.work,
                            growth.bytes,
                        )
                        .map_err(|_| "offset member normalization budget exhausted")
                    })
                    .map_err(error)?;
                facts.members.names.get(name) == normalized
            }
        }
        Name::Index(index) => exact_index(spelling, index),
    };
    let context = report.package.item_context(node.file, span.start)?;
    let adjusted = report
        .adjust_item(
            facts
                .members
                .identity(selected_field)
                .ok_or_else(|| error("offset field identity disappeared"))?
                .owner,
            context,
            plan.module,
        )
        .map_err(error)?;
    let field_context = if matches!(field.name, Name::Index(_)) {
        ItemContext::ROOT
    } else {
        adjusted.context
    };
    let private = match field.access {
        crate::resolve::model::Access::ExternalPrivate => true,
        crate::resolve::model::Access::Within(module) => {
            !report.package.is_descendant(adjusted.privacy, module)
        }
        crate::resolve::model::Access::Public => false,
    };
    if !name_matches
        || private
        || facts
            .members
            .field_in(selected_variant, field.name, field_context)
            != Some(selected_field)
    {
        return Err(error(
            "offset field differs from its contextual source selection or privacy",
        ));
    }
    Ok(())
}
