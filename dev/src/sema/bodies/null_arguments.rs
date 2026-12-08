//! Runtime validity diagnostics consume source identities, not pointer API spellings.
use super::{Checker, DefId, Error, Kind, NodeId, Target, Type, TypeId};
use crate::{
    resolve::{
        model::DefKind,
        unit::{FileId, NodeKey},
    },
    sema::{model::Scalar, safety::Level},
    support::{diagnostics::WarningCode, hash::HashMap, retained},
    syntax::ast::List,
};

#[derive(Default)]
pub(in crate::sema) struct Initializers {
    files: HashMap<FileId, HashMap<DefId, NodeKey>>,
}

#[derive(Clone, Copy)]
struct Contract {
    operands: usize,
    exempts_one_zst: bool,
}

impl Contract {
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
        if self.report.package.lint_cap().suppresses_lints()
            || self.report.resolution.source_bindings.is_none()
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
            let Some(contract) = self.pointer_diagnostic(callee).and_then(Contract::named) else {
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
            if contract.exempts_one_zst && self.one_aligned_zst(argument, pointee)? {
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

    fn one_aligned_zst(&mut self, node: NodeId, pointee: TypeId) -> Result<bool, Error> {
        if self.facts.types.is_sized(pointee) != Some(true)
            || self.facts.types.contains_parameters(pointee) != Some(false)
            || self.facts.types.contains_projections(pointee) != Some(false)
        {
            return Ok(false);
        }
        self.prepare_storage(node, pointee)?;
        if self
            .facts
            .layouts
            .demand(&self.facts.types, &self.facts.aggregates, pointee)
            .is_err()
        {
            return Ok(false);
        }
        Ok(self
            .facts
            .layouts
            .get(pointee)
            .is_some_and(|layout| layout.size == 0 && layout.align == 1))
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
            let node = self
                .report
                .package
                .unit(site.file)
                .configured
                .ast
                .node(site.node);
            if matches!(node.kind, Kind::Literal(_))
                && self
                    .facts
                    .node(site)
                    .is_some_and(|fact| matches!(fact.scalar, Some(Scalar::Integer(0))))
            {
                break Some(site);
            }
            if let Some((callee, args)) = self.direct_call(site)
                && args.start == args.end
                && matches!(
                    self.pointer_diagnostic(callee),
                    Some("ptr_null" | "ptr_null_mut")
                )
            {
                break Some(site);
            }
            let next = self.preceding_pointer_expression(site, node.kind)?;
            let Some(next) = next else {
                break None;
            };
            site = next;
        };
        crate::sema::header_attributes::reserve_source_contracts(self.facts, pending.len(), 0)?;
        origins.extend(pending.into_iter().map(|site| (site, origin)));
        Ok(origin)
    }

    fn preceding_pointer_expression(
        &mut self,
        site: NodeKey,
        syntax: Kind,
    ) -> Result<Option<NodeKey>, Error> {
        let next = match syntax {
            Kind::Group(value) | Kind::Attributed { value, .. } | Kind::Cast { value, .. } => {
                Some(value)
            }
            Kind::Block {
                statements, tail, ..
            } if statements.start == statements.end => tail,
            Kind::Call { arguments, .. } if arguments.end.saturating_sub(arguments.start) == 1 => {
                self.direct_call(site).and_then(|(callee, _)| {
                    matches!(
                        self.pointer_diagnostic(callee),
                        Some("ptr_from_ref" | "unsafe_cell_raw_get" | "transmute")
                    )
                    .then(|| {
                        self.report
                            .package
                            .unit(site.file)
                            .configured
                            .ast
                            .list(arguments)[0]
                    })
                })
            }
            Kind::MethodCall {
                receiver,
                arguments,
                ..
            }
            | Kind::GenericMethodCall {
                receiver,
                arguments,
                ..
            } if arguments.start == arguments.end => {
                self.facts.methods.calls.get(&site).and_then(|call| {
                    matches!(
                        self.pointer_diagnostic(call.method),
                        Some("ptr_cast" | "const_ptr_cast" | "ptr_cast_mut" | "ptr_cast_const")
                    )
                    .then_some(receiver)
                })
            }
            Kind::Name(..) | Kind::Path { .. } => {
                let Some(Target::Definition(id)) =
                    self.facts.node(site).and_then(|fact| fact.reference)
                else {
                    return Ok(None);
                };
                return self.immutable_pointer_initializer(id);
            }
            _ => None,
        };
        Ok(next.map(|node| NodeKey { node, ..site }))
    }

    fn direct_call(&self, site: NodeKey) -> Option<(DefId, List)> {
        let ast = &self.report.package.unit(site.file).configured.ast;
        let Kind::Call {
            mut callee,
            arguments,
        } = ast.node(site.node).kind
        else {
            return None;
        };
        while let Kind::Group(inner) | Kind::Attributed { value: inner, .. } = ast.node(callee).kind
        {
            callee = inner;
        }
        let Target::Definition(id) = self
            .facts
            .node(NodeKey {
                node: callee,
                ..site
            })?
            .reference?
        else {
            return None;
        };
        Some((id, arguments))
    }

    fn immutable_pointer_initializer(&mut self, id: DefId) -> Result<Option<NodeKey>, Error> {
        let Some(definition) = self.report.resolution.definitions.get(id.0 as usize) else {
            return Ok(None);
        };
        let Some(owner) = definition
            .node
            .filter(|_| definition.kind == DefKind::Local)
        else {
            return Ok(None);
        };
        let prior = self
            .facts
            .must_use_contracts
            .as_deref()
            .and_then(|contracts| contracts.pointer_initializers.as_deref())
            .and_then(|index| index.files.get(&owner.file));
        if let Some(entries) = prior {
            return Ok(entries.get(&id).copied());
        }
        let entries = self.index_pointer_initializers(owner.file)?;
        let found = entries.get(&id).copied();
        let contracts = self.facts.must_use_contracts.get_or_insert_default();
        contracts
            .pointer_initializers
            .get_or_insert_with(Box::default)
            .files
            .insert(owner.file, entries);
        Ok(found)
    }

    fn index_pointer_initializers(
        &mut self,
        file: FileId,
    ) -> Result<HashMap<DefId, NodeKey>, Error> {
        let unit = self.report.package.unit(file);
        let ast = &unit.configured.ast;
        crate::sema::header_attributes::reserve_source_contracts(self.facts, ast.nodes.len(), 0)?;
        let mut result = HashMap::default();
        for (ordinal, node) in ast.nodes.iter().enumerate() {
            if !unit.configured.active[ordinal] {
                continue;
            }
            let Kind::Let {
                mut pattern,
                value: Some(value),
                ..
            } = node.kind
            else {
                continue;
            };
            while let Kind::Group(inner) | Kind::Attributed { value: inner, .. } =
                ast.node(pattern).kind
            {
                pattern = inner;
            }
            if !matches!(
                ast.node(pattern).kind,
                Kind::Binding {
                    mutable: false,
                    by_ref: false,
                    subpattern: None,
                    ..
                }
            ) {
                continue;
            }
            let Some(binding) = self
                .facts
                .node(NodeKey {
                    file,
                    node: pattern,
                })
                .and_then(|fact| fact.binding)
            else {
                continue;
            };
            result.insert(binding, NodeKey { file, node: value });
        }
        crate::sema::header_attributes::reserve_source_contracts(
            self.facts,
            result.len(),
            retained::map(&result)
                .saturating_add(retained::new_map::<FileId, HashMap<DefId, NodeKey>>(1)),
        )?;
        Ok(result)
    }

    fn pointer_diagnostic(&self, definition: DefId) -> Option<&str> {
        let bindings = self.report.resolution.source_bindings.as_deref()?;
        let owner = self
            .report
            .resolution
            .definitions
            .get(definition.0 as usize)?
            .node?;
        bindings
            .extra_diagnostic_names(owner)
            .map(|name| self.report.package.names.get(name))
            .find(|name| {
                Contract::named(name).is_some()
                    || matches!(
                        *name,
                        "ptr_null"
                            | "ptr_null_mut"
                            | "ptr_from_ref"
                            | "unsafe_cell_raw_get"
                            | "transmute"
                            | "ptr_cast"
                            | "const_ptr_cast"
                            | "ptr_cast_mut"
                            | "ptr_cast_const"
                    )
            })
    }
}
