//! A naked function owns its native entry and may contain one raw assembly body.
use super::{Checker, Declarations, Error, Function, Kind, NodeId};
use crate::{
    resolve::{expansion::Report, unit::NodeKey},
    syntax::{
        assembly,
        ast::BlockFlavor,
        attribute::{Attribute, Input, Style},
        item::ItemKind,
    },
};

pub(in crate::sema) fn retain(
    report: &Report,
    facts: &mut Declarations,
    key: NodeKey,
    attribute: Attribute,
) -> Result<(), Error> {
    let ast = &report.package.unit(key.file).configured.ast;
    let error = |message| Error::at(key.file, attribute.span.start, message);
    if !attribute.unsafe_wrapper
        || attribute.style != Style::Outer
        || attribute.input != Input::Empty
    {
        return Err(error("invalid naked function attribute"));
    }
    if !matches!(ast.node(key.node).kind, Kind::Item(index)
        if matches!(ast.items[index as usize].kind, ItemKind::Function { body: Some(_), .. }))
    {
        return Err(error("naked requires a function with a body"));
    }
    facts.reserve_must_use_source(key, attribute.span)?;
    if !facts
        .assembly_facts
        .get_or_insert_default()
        .naked
        .insert(key)
    {
        return Err(error("duplicate naked function attribute"));
    }
    Ok(())
}

impl Checker<'_> {
    pub(super) fn validate_naked_function(
        &self,
        function: Function,
        body: NodeKey,
    ) -> Result<(), Error> {
        if !self.naked_attribute(function.node) {
            if matches!(
                self.facts.types.kind(function.signature),
                Some(super::Type::Function { convention, .. })
                    if convention.abi == crate::types::callable::Abi::Custom
            ) {
                return Err(Declarations::error(
                    self.report,
                    function.node,
                    "a function with the custom ABI must be naked",
                ));
            }
            return Ok(());
        }
        let unit = self.report.package.unit(body.file);
        let ast = &unit.configured.ast;
        let invalid = || {
            super::Declarations::error(
                self.report,
                body,
                "a naked function must contain one naked_asm invocation",
            )
        };
        if self.facts.is_const_function(function.definition) {
            return Err(super::Declarations::error(
                self.report,
                body,
                "a naked function cannot be const",
            ));
        }
        for &parameter in ast.list(function.parameters) {
            if let Kind::Parameter { pattern, .. } = ast.node(parameter).kind
                && !matches!(
                    ast.node(pattern).kind,
                    Kind::Wildcard
                        | Kind::Binding {
                            mutable: false,
                            by_ref: false,
                            subpattern: None,
                            ..
                        }
                )
            {
                return Err(super::Declarations::error(
                    self.report,
                    NodeKey {
                        node: parameter,
                        ..body
                    },
                    "a naked function requires plain parameter bindings",
                ));
            }
        }
        let mut work = vec![body.node];
        let mut found = false;
        while let Some(node) = work.pop() {
            if unit.configured.active.get(node.get() as usize) != Some(&true) {
                continue;
            }
            match ast.node(node).kind {
                Kind::Block {
                    flavor: BlockFlavor::Plain | BlockFlavor::Unsafe,
                    statements,
                    tail,
                }
                | Kind::Expansion {
                    children: statements,
                    tail,
                } => {
                    work.extend(tail);
                    work.extend(ast.list(statements).iter().rev().copied());
                }
                Kind::Statement { value, .. } | Kind::Attributed { value, .. } => work.push(value),
                Kind::Item(_) | Kind::EmptyStatement => {}
                Kind::InlineAssembly(args)
                    if !found && assembly::origin_options(ast, args) == assembly::NAKED =>
                {
                    found = true;
                }
                _ => return Err(invalid()),
            }
        }
        found.then_some(()).ok_or_else(invalid)
    }

    pub(super) fn require_naked_owner(&self, node: NodeId) -> Result<(), Error> {
        let owner = self
            .state
            .environment_owner
            .and_then(|id| self.facts.function_indices.get(&id))
            .and_then(|&index| self.facts.functions.get(index));
        if owner.is_some_and(|owner| self.naked_attribute(owner.node)) {
            return Ok(());
        }
        Err(self.error(node, "naked_asm requires a naked function"))
    }

    fn naked_attribute(&self, key: NodeKey) -> bool {
        self.facts
            .assembly_facts
            .as_deref()
            .is_some_and(|assembly| assembly.naked.contains(&key))
    }
}
