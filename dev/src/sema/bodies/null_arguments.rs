//! Null diagnostics consume resolved pointer operation identities.
use super::{Checker, Error, Kind, Type};
use crate::{
    resolve::unit::NodeKey,
    sema::safety::Level,
    support::{diagnostics::WarningCode, hash::HashMap, intrinsics::Intrinsic},
    syntax::ast::List,
};

#[derive(Clone, Copy)]
struct Contract {
    operands: usize,
    exempts_one_zst: bool,
}

impl Contract {
    const BOOTSTRAP: [Intrinsic; 3] = [
        Intrinsic::Copy,
        Intrinsic::CopyNonoverlapping,
        Intrinsic::WriteBytes,
    ];

    const fn intrinsic(intrinsic: Intrinsic) -> Option<Self> {
        let operands = match intrinsic {
            Intrinsic::Copy | Intrinsic::CopyNonoverlapping => 2,
            Intrinsic::WriteBytes => 1,
            _ => return None,
        };
        Some(Self {
            operands,
            exempts_one_zst: true,
        })
    }

    fn named(role: &str) -> Option<Self> {
        let (operands, exempts_one_zst) = match role {
            "ptr_read"
            | "ptr_read_unaligned"
            | "ptr_replace"
            | "ptr_write"
            | "ptr_write_bytes"
            | "ptr_write_unaligned" => (1, true),
            "slice_from_raw_parts" | "slice_from_raw_parts_mut" => (1, false),
            "ptr_copy" | "ptr_copy_nonoverlapping" | "ptr_swap" | "ptr_swap_nonoverlapping" => {
                (2, true)
            }
            _ => return None,
        };
        Some(Self {
            operands,
            exempts_one_zst,
        })
    }
}

impl Checker<'_> {
    pub(super) fn validate_null_arguments(&mut self) -> Result<(), Error> {
        let bootstrap = self.report.resolution.source_bindings.is_none();
        if self.report.package.lint_cap().suppresses_lints()
            || (bootstrap
                && !Contract::BOOTSTRAP
                    .iter()
                    .any(|&kind| self.facts.intrinsics.get(kind).is_some()))
        {
            return Ok(());
        }
        let mut origins = HashMap::default();
        for index in 0..self.state.calls.len() {
            let key = self.key(self.state.calls[index].0);
            if self.facts.safety_policies.invalid_null_arguments(key) == Level::Allow {
                continue;
            }
            let Some((callee, arguments)) = self.direct_call(key) else {
                continue;
            };
            let contract = if bootstrap {
                self.facts
                    .intrinsics
                    .identify(callee)
                    .and_then(Contract::intrinsic)
            } else {
                self.pointer_diagnostic(callee, Contract::named)
            };
            let Some(contract) = contract else {
                continue;
            };
            self.check_null_operands(key, arguments, contract, &mut origins)?;
        }
        Ok(())
    }

    fn check_null_operands(
        &mut self,
        key: NodeKey,
        arguments: List,
        contract: Contract,
        origins: &mut HashMap<NodeKey, Option<NodeKey>>,
    ) -> Result<(), Error> {
        let unit = self.report.package.unit(key.file);
        let arguments = unit.configured.ast.list(arguments);
        for (index, &argument) in arguments.iter().take(contract.operands).enumerate() {
            let site = NodeKey {
                node: argument,
                ..key
            };
            let Some(Type::Pointer { pointee, .. }) = self
                .facts
                .node(site)
                .and_then(|fact| self.facts.types.kind(fact.ty?))
            else {
                continue;
            };
            let Some(origin) = self.null_origin(site, origins)? else {
                continue;
            };
            // Pinned Rust stops argument scanning on a 1-aligned ZST here.
            if contract.exempts_one_zst
                && self
                    .pointer_lint_layout(argument, pointee)?
                    .is_some_and(|layout| layout.size == 0 && layout.align == 1)
            {
                break;
            }
            let message = if origin == site {
                "invalid null pointer in arguments"
            } else {
                "invalid null pointer in arguments (through a cast or binding)"
            };
            let offset = unit.configured.ast.node(argument).span.start;
            self.facts.must_use_diagnostic(
                self.report,
                key,
                offset,
                u32::try_from(index)
                    .map_err(|_| self.error(argument, "null argument index overflow"))?,
                WarningCode::InvalidNullArguments,
                message.into(),
            )?;
        }
        Ok(())
    }

    fn null_origin(
        &mut self,
        mut site: NodeKey,
        origins: &mut HashMap<NodeKey, Option<NodeKey>>,
    ) -> Result<Option<NodeKey>, Error> {
        let mut pending = Vec::new();
        let origin = loop {
            if let Some(&known) = origins.get(&site) {
                break known;
            }
            if pending.len() == 1_000_000 {
                return Err(self.error(site.node, "null argument provenance work budget exceeded"));
            }
            pending.push(site);
            let unit = self.report.package.unit(site.file);
            let node = unit.configured.ast.node(site.node);
            if let Kind::Literal(index) = node.kind
                && matches!(unit.literal(index), Ok(crate::literal::Value::Integer(value)) if value.magnitude == 0)
            {
                break Some(site);
            }
            if let Some((callee, args)) = self.direct_call(site)
                && args.start == args.end
                && self
                    .pointer_diagnostic(callee, |name| {
                        matches!(name, "ptr_null" | "ptr_null_mut").then_some(())
                    })
                    .is_some()
            {
                break Some(site);
            }
            let next = self.preceding_pointer_expression(site, node.kind)?;
            let Some((next, _)) = next else {
                break None;
            };
            site = next;
        };
        crate::sema::header_attributes::reserve_source_contracts(self.facts, pending.len(), 0)?;
        origins.extend(pending.into_iter().map(|site| (site, origin)));
        Ok(origin)
    }
}
