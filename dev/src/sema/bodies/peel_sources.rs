//! Typed provenance shared by the runtime pointer diagnostics.
use super::{Checker, DefId, Error, Kind, NodeId, Target, TypeId};
use crate::{
    abi::layout::Layout,
    resolve::{
        model::DefKind,
        unit::{FileId, NodeKey},
    },
    support::{hash::HashMap, retained},
    syntax::ast::List,
};

#[derive(Default)]
pub(in crate::sema) struct Initializers {
    files: HashMap<FileId, HashMap<DefId, NodeKey>>,
}

#[derive(Clone, Copy)]
pub(super) enum Passage {
    Initializer,
    Cast,
    RawGet,
}

impl Checker<'_> {
    pub(super) fn preceding_pointer_expression(
        &mut self,
        site: NodeKey,
        syntax: Kind,
    ) -> Result<Option<(NodeKey, Passage)>, Error> {
        let mut passage = Passage::Initializer;
        let next = match syntax {
            Kind::Group(value) | Kind::Attributed { value, .. } => Some(value),
            Kind::Cast { value, .. } => {
                passage = Passage::Cast;
                Some(value)
            }
            Kind::Block { tail, .. } => tail,
            Kind::Call { arguments, .. } if arguments.end.saturating_sub(arguments.start) == 1 => {
                let call = self.direct_call(site).and_then(|(callee, _)| {
                    self.pointer_diagnostic(callee, |name| match name {
                        "unsafe_cell_raw_get" => Some(true),
                        "ptr_from_ref" | "transmute" => Some(false),
                        _ => None,
                    })
                });
                passage = if call == Some(true) {
                    Passage::RawGet
                } else {
                    Passage::Cast
                };
                call.map(|_| {
                    self.report
                        .package
                        .unit(site.file)
                        .configured
                        .ast
                        .list(arguments)[0]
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
                passage = Passage::Cast;
                self.facts.methods.calls.get(&site).and_then(|call| {
                    self.pointer_diagnostic(call.method, |name| {
                        matches!(
                            name,
                            "ptr_cast" | "const_ptr_cast" | "ptr_cast_mut" | "ptr_cast_const"
                        )
                        .then_some(receiver)
                    })
                })
            }
            Kind::Name(..) | Kind::Path { .. } => {
                return Ok(self
                    .pointer_initializer(site)?
                    .map(|init| (init, Passage::Initializer)));
            }
            _ => None,
        };
        Ok(next.map(|node| (NodeKey { node, ..site }, passage)))
    }

    fn pointer_initializer(&mut self, site: NodeKey) -> Result<Option<NodeKey>, Error> {
        let Some(Target::Definition(id)) = self.facts.node(site).and_then(|fact| fact.reference)
        else {
            return Ok(None);
        };
        self.immutable_pointer_initializer(id)
    }

    pub(super) fn direct_call(&self, site: NodeKey) -> Option<(DefId, List)> {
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

    pub(super) fn pointer_diagnostic<T>(
        &self,
        definition: DefId,
        mut recognize: impl FnMut(&str) -> Option<T>,
    ) -> Option<T> {
        if let Some(role) = self
            .facts
            .source_bindings
            .as_deref()
            .and_then(|catalog| catalog.imported_pointer_diagnostic(definition))
        {
            return recognize(role.spelling());
        }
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
            .find_map(recognize)
    }

    pub(super) fn pointer_lint_layout(
        &mut self,
        node: NodeId,
        ty: TypeId,
    ) -> Result<Option<Layout>, Error> {
        if self.facts.types.is_sized(ty) != Some(true)
            || self.facts.types.contains_parameters(ty) != Some(false)
            || self.facts.types.contains_projections(ty) != Some(false)
        {
            return Ok(None);
        }
        self.prepare_storage(node, ty)?;
        if self
            .facts
            .layouts
            .demand(&self.facts.types, &self.facts.aggregates, ty)
            .is_err()
        {
            return Ok(None);
        }
        Ok(self.facts.layouts.get(ty).copied())
    }

    pub(super) fn pointer_lint_kind(&self, key: NodeKey) -> Kind {
        self.report
            .package
            .unit(key.file)
            .configured
            .ast
            .node(key.node)
            .kind
    }

    pub(super) fn pointer_lint_type(&self, key: NodeKey) -> Option<super::Type> {
        self.facts.types.kind(self.facts.node(key)?.ty?)
    }
}
