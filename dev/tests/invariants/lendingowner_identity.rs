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
