use super::Dispatcher;
use crate::{
    body::ir::Rvalue,
    pipeline, test_source,
    types::{Kind, TypeId},
};
type Result = std::result::Result<(), Box<dyn std::error::Error>>;

#[test]
fn generated_next_keeps_the_original_iterator_member_and_result() -> Result {
    let foundation = test_source::fixture("pa31/tests/spec/source-iteration/native-protocol.rs")?;
    let (headers, _) = foundation
        .split_once("impl Clone for u8")
        .ok_or("missing iteration source headers")?;
    let iteration = test_source::fixture("pa31/tests/spec/source-iteration-transport/provider.rs")?;
    let text = format!(
        "#![feature(gen_blocks)]\n{headers}
         #[lang=\"freeze\"] pub unsafe auto trait Freeze {{}}
         {iteration}
         #[lang=\"fused_iterator\"] pub trait FusedIterator: Iterator {{}}
         fn checked() {{
             let mut generator = gen {{
                 let item = 7u8;
                 yield item;
                 yield item;
             }};
             let _: Maybe<u8> = Iterator::next(&mut generator);
         }}"
    );
    let report = test_source::source_provider(&text, "generator_next")?;
    let pipeline::Analysis { mut facts, .. } = pipeline::analyze_source(&report)?;
    let program = crate::body::build(&report, &facts)?;
    let (_, generator) = facts
        .generator_blocks()
        .next()
        .ok_or("missing actual generated iterator")?;
    let next = generator
        .body
        .iteration()
        .ok_or("expected an iterator protocol")?
        .next;
    let owner = generator.body.owner;
    let requested = program
        .bodies
        .iter()
        .find_map(|body| {
            body.values.iter().find_map(|value| {
                let Rvalue::Call { callee, .. } = value.kind else {
                    return None;
                };
                let callable = body.values[callee.0 as usize].ty;
                matches!(facts.types.kind(callable), Some(Kind::FunctionItem { item, .. }) if item.0 == next.0)
                    .then_some(callable)
            })
        })
        .ok_or("missing the actual Iterator::next call")?;
    let mut dispatch = Dispatcher::new(0, 1)?;
    assert_eq!(dispatch.select(&mut facts, requested)?, requested);
    assert_eq!(dispatch.select(&mut facts, requested)?, requested);
    reject_changed_return(&mut facts, requested)?;
    prove_original(&report, &mut facts, owner)
}

fn prove_original(
    report: &crate::resolve::expansion::Report,
    facts: &mut super::Declarations,
    owner: crate::resolve::model::DefId,
) -> Result {
    let (templates, inputs) = crate::async_checks::prepare(report, facts)?;
    let checked = crate::async_checks::verify(facts, &templates, inputs)?;
    let key = crate::body::ir::BodyKey::GeneratorBody(owner);
    let collected = crate::body::regions::Collector::default().finish(facts)?;
    assert!(collected.bodies.iter().any(|contract| contract.key == key));
    let (template, input, proof) = checked
        .generator_body(key)
        .ok_or("missing the checked generator original")?;
    assert_eq!(
        template.body.key(),
        crate::body::ir::BodyKey::GeneratorBody(owner)
    );
    assert_eq!(input.key, proof.key);
    assert_eq!(template.body.source, proof.source);
    let sites = checked.yield_points(&facts.types, key)?;
    let [first, last] = sites else {
        return Err("expected both authored suspensions in the checked generator".into());
    };
    assert!(!first.live_after.is_empty());
    assert!(last.live_after.is_empty());
    let crate::body::ir::Owner::GeneratorBody { generator, .. } = template.body.owner else {
        return Err("checked proof lost the actual generator".into());
    };
    assert!(facts.types.storage_head(generator).is_err());
    pipeline::checked_generator_storage(report, facts, &checked)?;
    let shape = facts.types.storage_head(generator)?;
    let Some(Kind::Tuple(fields)) = facts.types.kind(shape) else {
        return Err("missing checked physical generator tuple".into());
    };
    let byte = TypeId::primitive(crate::types::Primitive::U8);
    assert_eq!(facts.types.list(fields), Some([byte, byte].as_slice()));
    Ok(())
}

fn reject_changed_return(facts: &mut super::Declarations, requested: TypeId) -> Result {
    let Some(Kind::FunctionItem {
        item,
        signature,
        arguments,
    }) = facts.types.kind(requested)
    else {
        return Err("missing selected function item".into());
    };
    let Some(Kind::Function {
        bound_regions,
        parameters,
        unsafe_,
        convention,
        ..
    }) = facts.types.kind(signature)
    else {
        return Err("missing selected signature".into());
    };
    let signature = facts.types.intern(Kind::Function {
        bound_regions,
        parameters,
        result: TypeId::UNIT,
        unsafe_,
        convention,
    })?;
    let forged = facts.types.intern(Kind::FunctionItem {
        item,
        signature,
        arguments,
    })?;
    let mut dispatch = Dispatcher::new(0, 1)?;
    let error = dispatch
        .select(facts, forged)
        .err()
        .ok_or("generator selection accepted a forged result")?;
    assert!(
        error.contains("generator next lost its actual Option result"),
        "{error}"
    );
    Ok(())
}
