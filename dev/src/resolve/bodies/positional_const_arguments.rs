//! After the direct path resolves, retire legacy const operands from the
//! runtime call and replay them through ordinary generic argument elaboration.
use super::{
    Context, DefId, DefKind, Error, Kind, List, Namespace, NodeId, NodeKey, Resolver, Target,
};
use crate::{
    expand::crate_syntax::ConfiguredSyntax,
    lex::token::Punctuation,
    literal::{self, Value},
    resolve::{guests::CrateSlot, package::Package, unit::FileId},
    support::hash::HashMap,
    syntax::{
        attribute::{Attribute, Input},
        item::{GenericFlavor, ItemKind},
        token_tree::{Delimiter, Forest, TreeKind},
    },
};

#[derive(Default)]
pub(in crate::resolve) struct SourceLegacyCalls {
    headers: HashMap<DefId, SourceHeader>,
    arguments: HashMap<NodeKey, List>,
}

struct SourceHeader {
    krate: CrateSlot,
    positions: Box<[u32]>,
    runtime: u32,
}

impl SourceLegacyCalls {
    pub(crate) fn arguments(&self, callee: NodeKey) -> Option<List> {
        self.arguments.get(&callee).copied()
    }

    pub(crate) fn is_operand(&self, package: &Package, operand: NodeKey) -> bool {
        let ast = &package.unit(operand.file).configured.ast;
        self.arguments.iter().any(|(callee, arguments)| {
            callee.file == operand.file && ast.list(*arguments).contains(&operand.node)
        })
    }
}

enum ResolvedHeader {
    Imported { positions: Box<[u32]>, runtime: u32 },
    Guest { positions: Box<[u32]>, runtime: u32 },
}

impl Resolver<'_> {
    /// Index `#[rustc_legacy_const_generics(...)]` free functions for cross-crate
    /// calls inside a multi-crate source session. Same-crate calls remain outside
    /// this index so local declaration contracts stay unchanged.
    pub(super) fn prepare_guest_legacy_const_calls(&mut self) -> Result<(), Error> {
        if self.package.guest_state().is_none() {
            return Ok(());
        }
        let mut raw = HashMap::default();
        for (index, unit) in self.package.units.iter().enumerate() {
            if unit.include_context.is_some() {
                continue;
            }
            let file = FileId(
                u32::try_from(index)
                    .map_err(|_| Error::at(FileId(0), 0, "too many source files"))?,
            );
            for owner in &unit.configured.owners {
                if !owner.enabled {
                    continue;
                }
                for (attribute, forest) in unit.retained_attributes(owner.attributes.clone()) {
                    if attribute.name(forest, unit.source.text())
                        != Some("rustc_legacy_const_generics")
                    {
                        continue;
                    }
                    if let Some((item_node, positions, runtime)) =
                        parse_source_header(unit, owner.node, attribute, forest)
                    {
                        raw.insert(
                            NodeKey {
                                file,
                                node: item_node,
                            },
                            (positions, runtime),
                        );
                    }
                    break;
                }
            }
        }
        if raw.is_empty() {
            return Ok(());
        }
        let mut headers = HashMap::default();
        for (index, definition) in self.facts.definitions.iter().enumerate() {
            if definition.kind != DefKind::Function {
                continue;
            }
            let Some(key) = definition.node else {
                continue;
            };
            let Some((positions, runtime)) = raw.remove(&key) else {
                continue;
            };
            let def = DefId(
                u32::try_from(index).map_err(|_| Error::at(key.file, 0, "too many definitions"))?,
            );
            let module = self.facts.scopes[definition.scope.0 as usize].module;
            let krate = self.package.modules[module.0 as usize].krate;
            headers.insert(
                def,
                SourceHeader {
                    krate,
                    positions,
                    runtime,
                },
            );
        }
        if !headers.is_empty()
            && let Some(guests) = self.package.guest_state_mut()
        {
            guests.legacy_const = Some(Box::new(SourceLegacyCalls {
                headers,
                arguments: HashMap::default(),
            }));
        }
        Ok(())
    }

    pub(super) fn legacy_call_candidate(&self, context: Context, callee: NodeId) -> bool {
        let imported = self
            .facts
            .crates
            .as_deref()
            .is_some_and(crate::resolve::crates::Imported::has_legacy_const_calls);
        let guest = self
            .package
            .guest_state()
            .and_then(|guests| guests.legacy_const.as_deref())
            .is_some_and(|calls| !calls.headers.is_empty());
        if !imported && !guest {
            return false;
        }
        let ast = &self.package.unit(context.file).configured.ast;
        ast.path_segments(callee).is_some_and(|(_, segments)| {
            segments.iter().all(|segment| {
                matches!(ast.node(*segment).kind, Kind::Name(..) | Kind::CrateRoot(_))
            })
        })
    }

    pub(super) fn resolve_legacy_call(
        &mut self,
        context: Context,
        node: NodeId,
        callee: NodeId,
        written: List,
    ) -> Result<(), Error> {
        let first = self.facts.references.len();
        self.visit(context, callee, Namespace::Value)?;
        let key = NodeKey {
            node: callee,
            file: context.file,
        };
        let header = self.lookup_legacy_header(context, first, key);
        if let Some(header) = header {
            let (positions, runtime, is_imported) = match header {
                ResolvedHeader::Imported { positions, runtime } => (positions, runtime, true),
                ResolvedHeader::Guest { positions, runtime } => (positions, runtime, false),
            };
            let syntax = &mut self.package.units[context.file.0 as usize].configured;
            let (arguments, constants) = partition(syntax, written, &positions, runtime, callee)
                .map_err(|error| self.error(context, node, error))?;
            if is_imported {
                let imports = self
                    .facts
                    .crates
                    .as_deref_mut()
                    .ok_or_else(|| Error::unlocated("missing imported legacy const state"))?;
                imports.record_legacy_const_arguments(
                    key,
                    constants,
                    written.end - written.start,
                )?;
            } else {
                let calls = self
                    .package
                    .guest_state_mut()
                    .and_then(|guests| guests.legacy_const.as_deref_mut())
                    .ok_or_else(|| Error::unlocated("missing guest legacy const state"))?;
                calls.arguments.insert(key, constants);
            }
            self.package.units[context.file.0 as usize]
                .configured
                .ast
                .nodes[node.get() as usize]
                .kind = Kind::Call { callee, arguments };
        }
        let ast = &self.package.unit(context.file).configured.ast;
        self.visits.extend(
            ast.list(written)
                .iter()
                .rev()
                .map(|&argument| (context, argument, Namespace::Value)),
        );
        Ok(())
    }

    fn lookup_legacy_header(
        &self,
        context: Context,
        first: usize,
        key: NodeKey,
    ) -> Option<ResolvedHeader> {
        let reference = self.facts.references.get(first)?;
        let Target::Definition(definition) = reference.target else {
            return None;
        };
        if reference.node != key {
            return None;
        }
        if let Some(header) = self
            .facts
            .crates
            .as_deref()
            .and_then(|imports| imports.legacy_const_header(definition))
        {
            return Some(ResolvedHeader::Imported {
                positions: header.positions.clone(),
                runtime: header.runtime,
            });
        }
        let caller_krate = self.package.modules[context.module.0 as usize].krate;
        let header = self
            .package
            .guest_state()?
            .legacy_const
            .as_deref()?
            .headers
            .get(&definition)?;
        (header.krate != caller_krate).then(|| ResolvedHeader::Guest {
            positions: header.positions.clone(),
            runtime: header.runtime,
        })
    }
}

fn parse_source_header(
    unit: &crate::resolve::unit::Unit,
    mut node: NodeId,
    attribute: Attribute,
    forest: &Forest,
) -> Option<(NodeId, Box<[u32]>, u32)> {
    let ast = &unit.configured.ast;
    while let Kind::Attributed { value, .. } = ast.node(node).kind {
        node = value;
    }
    let Kind::Item(index) = ast.node(node).kind else {
        return None;
    };
    let item = ast.items[index as usize];
    let ItemKind::Function { parameters, .. } = item.kind else {
        return None;
    };
    let positions = parse_positions(unit.source.text(), attribute, forest)?;
    let mut formals = 0usize;
    for mut generic in ast.list(item.generics).iter().copied() {
        if unit.configured.active.get(generic.get() as usize) != Some(&true) {
            continue;
        }
        while let Kind::Attributed { value, .. } = ast.node(generic).kind {
            generic = value;
        }
        let Kind::Generic(index) = ast.node(generic).kind else {
            return None;
        };
        if ast.generics[index as usize].flavor != GenericFlavor::Const {
            return None;
        }
        formals += 1;
    }
    let runtime = ast
        .list(parameters)
        .iter()
        .filter(|param| unit.configured.active.get(param.get() as usize) == Some(&true))
        .count();
    let total = formals.checked_add(runtime)?;
    if positions.len() != formals
        || positions.iter().any(|&pos| (pos as usize) >= total)
        || has_duplicates(&positions)
    {
        return None;
    }
    let runtime = u32::try_from(runtime).ok()?;
    Some((node, positions.into_boxed_slice(), runtime))
}

fn parse_positions(source: &str, attribute: Attribute, forest: &Forest) -> Option<Vec<u32>> {
    let Input::Delimited(group) = attribute.input else {
        return None;
    };
    if attribute.unsafe_wrapper
        || !forest.tree(group).is_some_and(|tree| {
            matches!(
                tree.kind,
                TreeKind::Group {
                    delimiter: Delimiter::Parenthesis,
                    ..
                }
            )
        })
    {
        return None;
    }
    let range = forest.children(group)?;
    let mut index = range.start;
    let mut result = Vec::new();
    while index < range.end {
        let token = forest.token(index)?;
        let Some(Value::Integer(value)) = literal::interpret(source, token).ok()? else {
            return None;
        };
        if value.suffix.is_some() {
            return None;
        }
        let position = u32::try_from(value.magnitude).ok()?;
        result.push(position);
        index += 1;
        if index < range.end {
            if !forest.punctuation(index, Punctuation::Comma) {
                return None;
            }
            index += 1;
        }
    }
    (!result.is_empty()).then_some(result)
}

fn has_duplicates(positions: &[u32]) -> bool {
    positions
        .iter()
        .enumerate()
        .any(|(index, value)| positions[index + 1..].contains(value))
}

fn partition<L>(
    syntax: &mut ConfiguredSyntax<L>,
    written: List,
    positions: &[u32],
    runtime: u32,
    callee: NodeId,
) -> Result<(List, List), &'static str> {
    let count = syntax
        .ast
        .list(written)
        .iter()
        .filter(|node| syntax.active[node.get() as usize])
        .count();
    if count != runtime as usize + positions.len() {
        return Err("legacy const call argument count mismatch");
    }
    let edges = &mut syntax.ast.edges;
    let start = u32::try_from(edges.len()).map_err(|_| "syntax argument index overflow")?;
    let split = start
        .checked_add(runtime)
        .ok_or("syntax argument index overflow")?;
    let end = split
        .checked_add(u32::try_from(positions.len()).map_err(|_| "syntax argument index overflow")?)
        .ok_or("syntax argument index overflow")?;
    edges
        .try_reserve(count)
        .map_err(|_| "cannot reserve legacy const arguments")?;
    edges.resize(end as usize, callee);
    let active = &syntax.active;
    let mut runtime = start;
    let mut ordinal = 0u32;
    for index in written.start..written.end {
        let argument = edges[index as usize];
        if !active[argument.get() as usize] {
            continue;
        }
        if let Some(slot) = positions.iter().position(|&pos| pos == ordinal) {
            let slot = u32::try_from(slot).map_err(|_| "legacy const argument index overflow")?;
            edges[(split + slot) as usize] = argument;
        } else {
            edges[runtime as usize] = argument;
            runtime += 1;
        }
        ordinal += 1;
    }
    Ok((List { start, end: split }, List { start: split, end }))
}
