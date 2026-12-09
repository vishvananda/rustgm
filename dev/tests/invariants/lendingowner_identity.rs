use super::*;
use crate::resolve::{package::ModuleId, unit::FileId};

#[test]
fn deferred_async_closure_owner_is_not_an_async_block_or_plain_closure()
-> Result<(), Box<dyn std::error::Error>> {
    let report = crate::test_source::resolve(
        "fn main() { let _ = async |n: u32| n; let _ = async { 3u32 }; let _ = |n: u32| n; }",
        true,
    )?;
    let scope = ModuleId(0);
    let ast = &report.package.unit(FileId(0)).configured.ast;
    let mut closure = None;
    let mut block = None;
    for node in 0..ast.nodes.len() {
        let node = NodeId::new(u32::try_from(node)?);
        match ast.node(node).kind {
            Kind::Closure {
                asynchronous: true,
                body,
                ..
            } => {
                let owner = report
                    .resolution
                    .async_closure(scope, node)
                    .ok_or("closure declaration")?;
                let declaration = &report.resolution.definitions[owner.0 as usize];
                assert_eq!(declaration.node.map(|key| key.node), Some(node));
                assert_ne!(body, node);
                assert!(report.resolution.async_block(scope, node).is_none());
                closure = Some(owner);
            }
            Kind::Closure {
                asynchronous: false,
                ..
            } => {
                assert!(report.resolution.async_closure(scope, node).is_none());
            }
            Kind::Block {
                flavor: crate::syntax::ast::BlockFlavor::Async,
                ..
            } => {
                block = report.resolution.async_block(scope, node);
                assert!(report.resolution.async_closure(scope, node).is_none());
            }
            _ => {}
        }
    }
    assert!(closure.is_some() && block.is_some() && closure != block);
    Ok(())
}

#[test]
fn authored_async_closure_retains_its_body_output_before_lending_execution()
-> Result<(), Box<dyn std::error::Error>> {
    use crate::types::{Kind as Type, Primitive, TypeId, closure::Declaration};
    let report = crate::test_source::resolve(
        "fn main() { let _deferred = async |n: u32| n; let _ordinary = |n: u32| n; }",
        true,
    )?;
    let analysis = crate::pipeline::analyze_source(&report)?;
    let bodies = analysis.facts.closures.all();
    assert_eq!(bodies.len(), 2);
    let (deferred, ordinary): (Vec<_>, Vec<_>) = bodies.iter().partition(|body| {
        analysis
            .facts
            .types
            .closure_declaration(body.identity)
            .is_some_and(Declaration::deferred)
    });
    let [deferred] = deferred.as_slice() else {
        return Err("exactly one authored deferred body".into());
    };
    assert_eq!(ordinary.len(), 1);
    assert!(matches!(analysis.facts.types.kind(deferred.signature),
        Some(Type::Function { result, .. }) if result == TypeId::primitive(Primitive::U32)));
    assert_eq!(
        deferred.deferred,
        report
            .resolution
            .async_closure(ModuleId(0), deferred.source.node)
    );
    let receiver = deferred.execution.ok_or("actual lending receiver")?;
    assert_eq!(receiver.universals, deferred.universals + 1);
    assert_eq!(receiver.receiver, crate::types::closure::CallKind::Shared);
    Ok(())
}
