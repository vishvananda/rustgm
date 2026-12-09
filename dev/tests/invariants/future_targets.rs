//! Real closed helper selection keeps report ownership and registry readiness.
use super::*;
use crate::{pipeline, resolve::model::DefId, test_source, types::Primitive};
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;

#[test]
fn helper_target_requires_actual_report_closed_arguments_and_registration() -> Result {
    let source = test_source::fixture("pa44/tests/spec/async-drop-helper/reified.rs")?;
    let report = test_source::source_provider(&source, "async_target")?;
    let mut facts = pipeline::analyze_source(&report)?.facts;
    let definition = facts
        .source_bindings
        .as_deref()
        .and_then(|catalog| catalog.language(LangItem::AsyncDropInPlace))
        .ok_or("actual helper declaration")?
        .definition;
    let closed = facts
        .nodes
        .iter()
        .flatten()
        .filter_map(|node| node.ty)
        .find(|&ty| {
            matches!(facts.types.kind(ty), Some(Kind::FunctionItem { item, arguments, .. })
                if item.0 == definition.0 && facts.types.arguments(arguments).is_some_and(|mut args|
                    args.next() == Some(Argument::Type(TypeId::primitive(Primitive::U8)))
                    && args.next().is_none()))
        })
        .ok_or("actual reified closed helper")?;
    let selected = Instance::new(&facts.types, closed)?;
    let expected = Some(TypeId::primitive(Primitive::U8));
    for _ in 0..32 {
        assert_eq!(target(&report, &facts, selected)?, expected);
        assert!(crate::sema::compiler_items::check_const_drop_glue(&facts, selected).is_err());
    }
    let foreign = test_source::source_provider(&source, "other_async_target")?;
    assert!(target(&foreign, &facts, selected).is_err());
    let mut foreign_registration =
        Box::<crate::sema::compiler_items::async_registration::Registration>::default();
    foreign_registration.declaration = Some(DefId(u32::MAX));
    facts
        .source_bindings
        .as_deref_mut()
        .ok_or("catalog")?
        .async_destruction_registration = Some(foreign_registration);
    assert!(target(&report, &facts, selected).is_err());
    facts
        .source_bindings
        .as_deref_mut()
        .ok_or("catalog")?
        .async_destruction_registration = None;
    assert_eq!(target(&report, &facts, selected)?, expected);
    let declared = facts.definitions[definition.0 as usize].ok_or("generic declaration")?;
    let open = Instance::new(&facts.types, declared)?;
    assert!(target(&report, &facts, open).is_err());
    Ok(())
}

#[test]
fn unused_static_receiver_cannot_authorize_general_async_cleanup_borrows() -> Result {
    let source = test_source::fixture("pa44/tests/spec/async-destructors/unused-static.rs")?;
    let report = test_source::source_provider(&source, "static_async_receiver")?;
    let facts = pipeline::analyze_source(&report)?.facts;
    let error = crate::sema::compiler_items::async_cleanup::operation(&report, &facts)
        .err()
        .ok_or("static receiver authorized a general cleanup borrow")?;
    assert!(
        error.message.contains("demanded AsyncDrop requires"),
        "{error}"
    );
    Ok(())
}

#[test]
fn actual_async_destructor_selects_the_closed_generic_authored_future() -> Result {
    use super::super::adrop_recipe::{Method, Place, dropee_order::Operation};
    use crate::types::ItemId;
    let source = test_source::fixture("pa44/tests/spec/async-destructors/actual-generic.rs")?;
    let report = test_source::source_provider(&source, "closed_async_drop")?;
    let mut facts = pipeline::analyze_source(&report)?.facts;
    let item = facts
        .destructors
        .async_implementations()
        .next()
        .ok_or("actual generic async destructor registration")?
        .item;
    let argument = TypeId::primitive(Primitive::U8);
    let arguments = facts.types.intern_arguments(&[Argument::Type(argument)])?;
    let target = facts.types.intern(Kind::Adt(item, arguments))?;
    let method = super::super::adrop_dispatch::selected(&report, &mut facts, target)?
        .ok_or("checked source async destructor")?;
    let Some(Kind::FunctionItem {
        item: ItemId(member),
        arguments: inputs,
        ..
    }) = facts.types.kind(method.ty())
    else {
        return Err("actual selected destructor function".into());
    };
    assert_eq!(
        facts
            .types
            .arguments(inputs)
            .ok_or("actual arguments")?
            .collect::<Vec<_>>(),
        [Argument::Type(argument)]
    );
    assert!(facts.authored_async_family(DefId(member))?.is_some());
    let elements = facts.types.intern_list(&[argument, target, target])?;
    let tuple = facts.types.intern(Kind::Tuple(elements))?;
    let product = super::super::adrop_recipe::Plan::build(&report, &mut facts, tuple)?;
    let (root, recipes) = product.parts();
    assert_eq!(root, tuple);
    let (_, super::super::adrop_recipe::Recipe::Product { fields, .. }) = recipes
        .last()
        .ok_or("missing ordered async cleanup product")?
    else {
        return Err("async cleanup product was reduced to ordinary drop".into());
    };
    assert_eq!(
        fields.as_ref(),
        [
            (
                Place::Field(crate::sema::members::Selection::Tuple(1)),
                target
            ),
            (
                Place::Field(crate::sema::members::Selection::Tuple(2)),
                target
            ),
        ]
    );
    check_array_element_order(&report, &mut facts, target, method)?;
    let mut visited = Vec::new();
    product.for_each_operation(&mut facts, |_, path, operation| {
        if !matches!(operation, Operation::Method(Method::Asynchronous(actual)) if actual == method)
        {
            return Err("cleanup selected a different method for a child");
        }
        visited.push(path.to_vec());
        Ok(())
    })?;
    assert_eq!(visited, [vec![fields[0]], vec![fields[1]]]);
    let region = crate::types::RegionId::bound(0, 0)?;
    let children = product.child_storage(&mut facts, region)?;
    let [first, second] = children.as_slice() else {
        return Err("one suspended coordinate for each invoked child".into());
    };
    assert_eq!(first, second);
    let Some(Kind::Future {
        identity,
        arguments,
    }) = facts.types.kind(*first)
    else {
        return Err("child storage must be its actual opened application".into());
    };
    assert_eq!(
        facts
            .authored_async_family(DefId(member))?
            .map(|family| family.identity),
        Some(identity)
    );
    assert!(
        facts
            .types
            .arguments(arguments)
            .ok_or("child captures")?
            .any(|argument| argument == Argument::Lifetime(region))
    );
    assert!(super::super::adrop_dispatch::selected(&report, &mut facts, argument)?.is_none());
    Ok(())
}

fn check_array_element_order(
    report: &crate::resolve::expansion::Report,
    facts: &mut crate::sema::model::Declarations,
    target: TypeId,
    method: crate::types::instance::Instance,
) -> Result {
    use super::super::adrop_recipe::{Method, Place, dropee_order::Operation};
    let array = facts.types.intern(Kind::Array {
        element: target,
        length: 2,
    })?;
    let array = super::super::adrop_recipe::Plan::build(report, facts, array)?;
    let mut indices = Vec::new();
    array.for_each_operation(facts, |_, path, operation| {
        if !matches!(operation, Operation::Method(Method::Asynchronous(actual)) if actual == method)
        {
            return Err("array cleanup selected a different element destructor");
        }
        let [(Place::Element(index), actual)] = path else {
            return Err("array cleanup did not name an actual element");
        };
        if *actual != target {
            return Err("array cleanup changed the element type");
        }
        indices.push(*index);
        Ok(())
    })?;
    assert_eq!(indices, [0, 1]);
    Ok(())
}
