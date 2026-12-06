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
             let mut generator = gen {{ yield 7u8; }};
             let _: Maybe<u8> = Iterator::next(&mut generator);
         }}"
    );
    let report = test_source::source_provider(&text, "generator_next")?;
    let pipeline::Analysis { mut facts, .. } = pipeline::analyze_source(&report)?;
    let program = crate::body::build(&report, &facts)?;
    let next = facts
        .generator_blocks()
        .next()
        .ok_or("missing actual generated iterator")?
        .1
        .iteration
        .next;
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
    reject_changed_return(&mut facts, requested)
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
