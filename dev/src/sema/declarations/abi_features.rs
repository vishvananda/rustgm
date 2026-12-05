//! ABI headers share one macro-authority session; bodies are never rescanned.
use crate::{
    resolve::{
        bindings::FeatureName,
        expansion::Report,
        package::{Error, Package},
        unit::FileId,
    },
    syntax::{
        ast::{Kind, NodeId},
        item::ItemKind,
        token_tree::Span,
    },
};

pub(super) fn validate(report: &Report) -> Result<(), Error> {
    let unadjusted = report
        .package
        .requested_unadjusted_abi()
        .map_err(Error::unlocated)?;
    let custom = report
        .package
        .requested_custom_abi()
        .map_err(Error::unlocated)?;
    if unadjusted && custom {
        return Ok(());
    }
    let mut session = report.macro_allowances();
    visit(&report.package, |file, span, abi| {
        let (name, granted) = match abi {
            Experimental::Unadjusted => ("abi_unadjusted", unadjusted),
            Experimental::Custom => ("abi_custom", custom),
        };
        if granted {
            return Ok(());
        }
        let feature = FeatureName::new(name).map_err(Error::unlocated)?;
        if session.allows_at(file, span, &feature)? {
            return Ok(());
        }
        Err(Error::at(
            file,
            span.start,
            match abi {
                Experimental::Unadjusted => {
                    "unadjusted ABI requires abi_unadjusted or its actual macro allowance"
                }
                Experimental::Custom => {
                    "custom ABI requires abi_custom or its actual macro allowance"
                }
            },
        ))
    })
}

enum Experimental {
    Unadjusted,
    Custom,
}

fn visit(
    package: &Package,
    mut check: impl FnMut(FileId, Span, Experimental) -> Result<(), Error>,
) -> Result<(), Error> {
    for (file, unit) in package.units.iter().enumerate() {
        if unit.include_context.is_some() {
            continue;
        }
        let file = FileId(u32::try_from(file).map_err(|_| Error::unlocated("ABI file overflow"))?);
        let headers = unit
            .configured
            .ast
            .items
            .iter()
            .filter_map(|item| match item.kind {
                ItemKind::Function { abi, .. } => abi.literal(),
                ItemKind::ExternBlock { abi, .. } => abi,
                _ => None,
            });
        let pointers = unit
            .configured
            .ast
            .function_types
            .iter()
            .filter_map(|ty| ty.abi.literal());
        for node in headers.chain(pointers) {
            if let Some((span, abi)) =
                experimental(unit, node).map_err(|message| Error::at(file, 0, message))?
            {
                check(file, span, abi)?;
            }
        }
    }
    Ok(())
}

fn experimental(
    unit: &crate::resolve::unit::Unit,
    node: NodeId,
) -> Result<Option<(Span, Experimental)>, &'static str> {
    if unit.configured.active.get(node.get() as usize) != Some(&true) {
        return Ok(None);
    }
    let constructor = unit.configured.ast.node(node);
    let literal = if let Kind::Group(value) = constructor.kind {
        unit.configured.ast.node(value)
    } else {
        constructor
    };
    let Kind::Literal(index) = literal.kind else {
        return Err("ABI requires its parsed string literal");
    };
    let crate::literal::Value::String(value) = unit.literal(index).map_err(|e| e.message)? else {
        return Ok(None);
    };
    Ok(match value.as_ref() {
        b"unadjusted" => Some((constructor.span, Experimental::Unadjusted)),
        b"custom" => Some((constructor.span, Experimental::Custom)),
        _ => None,
    })
}
