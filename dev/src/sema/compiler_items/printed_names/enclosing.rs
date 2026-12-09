//! Where a declaration or closure sits: the resolver's scopes give its
//! module, its trait or impl, or the body of the function, constant or
//! static that encloses it, and the closures it is nested in.
//!
//! A closure scope is a label barrier that is not an item barrier; an item
//! body whose generic parameters moved to a rib keeps its label barrier
//! under that barrier rib. Bodies whose path rustc spells with another
//! segment fail closed: async function bodies, async closures and inline
//! constants, and declarations inside closures.
use super::printer::Printer;
use crate::{
    resolve::{
        model::{DefId, DefKind, Definition, Origin, ScopeId},
        package::ModuleId,
        unit::NodeKey,
    },
    sema::{associated::OwnerId, closures::Body},
    syntax::{ast::Kind, item::ItemKind},
};

/// A coarse runaway guard on one lexical walk.
const STEPS: usize = 1 << 16;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Parent {
    Module(ModuleId),
    /// A member of a trait or impl.
    Associated(OwnerId),
    /// A declaration in the body of a function, constant or static.
    Item(DefId),
}

impl Printer<'_> {
    pub(super) fn parent(
        &self,
        id: DefId,
        definition: &Definition,
    ) -> Result<Parent, &'static str> {
        let frame = self
            .report
            .resolution
            .scopes
            .get(definition.scope.0 as usize)
            .ok_or("type name declaration has no actual scope")?;
        if frame.associated {
            return self
                .facts
                .associated
                .owner(id)
                .map(Parent::Associated)
                .ok_or("type name member has no associated owner");
        }
        self.scope_parent(definition.scope)
    }
    /// The module or item whose body holds an impl.
    pub(super) fn implementation_parent(
        &self,
        owner: &crate::sema::associated::Owner,
    ) -> Result<Parent, &'static str> {
        let resolution = &self.report.resolution;
        let body = self.definition(owner.self_definition)?.scope;
        let mut scope = resolution
            .scopes
            .get(body.0 as usize)
            .and_then(|frame| frame.parent)
            .ok_or("type name implementation has no enclosing scope")?;
        if resolution.parameter_rib(body) == Some(scope) {
            scope = resolution
                .scopes
                .get(scope.0 as usize)
                .and_then(|frame| frame.parent)
                .ok_or("type name implementation has no enclosing scope")?;
        }
        self.scope_parent(scope)
    }
    fn scope_parent(&self, scope: ScopeId) -> Result<Parent, &'static str> {
        let resolution = &self.report.resolution;
        let frame = resolution
            .scopes
            .get(scope.0 as usize)
            .ok_or("type name declaration has no actual scope")?;
        if resolution.module_scopes.get(frame.module.0 as usize) == Some(&scope) {
            return Ok(Parent::Module(frame.module));
        }
        if frame.associated {
            return Err("type name declaration is inside an associated item");
        }
        self.enclosing_item(scope).map(Parent::Item)
    }
    /// The function, constant or static whose body holds `start`.
    fn enclosing_item(&self, start: ScopeId) -> Result<DefId, &'static str> {
        let resolution = &self.report.resolution;
        let scopes = &resolution.scopes;
        let mut chain = Vec::new();
        let mut scope = start;
        let barrier = loop {
            let frame = scopes
                .get(scope.0 as usize)
                .ok_or("type name declaration has no actual scope")?;
            if frame.barrier {
                break scope;
            }
            if frame.label_barrier {
                match resolution.parameter_rib(scope) {
                    Some(rib) if scopes.get(rib.0 as usize).is_some_and(|rib| rib.barrier) => {
                        break rib;
                    }
                    _ => return Err("type name of a declaration in a closure is not implemented"),
                }
            }
            if chain.len() >= STEPS {
                return Err("type name scope walk exceeds its work budget");
            }
            chain.push(scope);
            scope = frame
                .parent
                .ok_or("type name declaration has no enclosing item")?;
        };
        let frame = scopes
            .get(barrier.0 as usize)
            .ok_or("type name declaration has no actual scope")?;
        let parent = frame
            .parent
            .ok_or("type name declaration has no enclosing item")?;
        let mut found = None;
        for (index, (_, _, binding)) in resolution.bindings.scope(parent).enumerate() {
            if index >= STEPS {
                return Err("type name scope walk exceeds its work budget");
            }
            let Some(candidate) = resolution.definitions.get(binding.target.0 as usize) else {
                continue;
            };
            if binding.origin != Origin::Direct
                || candidate.scope != parent
                || !matches!(
                    candidate.kind,
                    DefKind::Function | DefKind::Const | DefKind::Static
                )
            {
                continue;
            }
            let Some(&body) = candidate
                .node
                .and_then(|node| resolution.node_scopes.get(&(frame.module, node.node)))
            else {
                continue;
            };
            if body == barrier || resolution.parameter_rib(body) == Some(barrier) {
                found = Some(binding.target);
                break;
            }
        }
        let item =
            found.ok_or("type name of a declaration in an unnamed body is not implemented")?;
        self.require_plain_body(item, frame.module, &chain)?;
        Ok(item)
    }
    /// Whether rustc spells `owner`'s body, between it and `chain`, with no
    /// segment of its own: no async body, and no inline constant in `chain`.
    fn require_plain_body(
        &self,
        owner: DefId,
        module: ModuleId,
        chain: &[ScopeId],
    ) -> Result<(), &'static str> {
        if self.asynchronous(self.definition(owner)?)? {
            return Err("type name of a declaration in an async body is not implemented");
        }
        let node_scopes = &self.report.resolution.node_scopes;
        let inline = self
            .facts
            .inline_constants
            .as_deref()
            .into_iter()
            .flat_map(crate::sema::inline_constants::Registry::bodies);
        for (index, constant) in inline.enumerate() {
            if index >= STEPS {
                return Err("type name scope walk exceeds its work budget");
            }
            if node_scopes
                .get(&(module, constant.source.node))
                .is_some_and(|scope| chain.contains(scope))
            {
                return Err("type name of a declaration in an inline constant is not implemented");
            }
        }
        Ok(())
    }
    fn syntax(&self, node: NodeKey) -> Result<Kind, &'static str> {
        self.report
            .package
            .units
            .get(node.file.0 as usize)
            .and_then(|unit| unit.configured.ast.nodes.get(node.node.get() as usize))
            .map(|node| node.kind)
            .ok_or("type name declaration has no actual syntax")
    }
    /// Whether a function is `async`, so that rustc nests its body's contents.
    fn asynchronous(&self, definition: &Definition) -> Result<bool, &'static str> {
        let Some(node) = definition.node else {
            return Ok(false);
        };
        let Kind::Item(index) = self.syntax(node)? else {
            return Ok(false);
        };
        let item = self
            .report
            .package
            .units
            .get(node.file.0 as usize)
            .and_then(|unit| unit.configured.ast.items.get(index as usize))
            .ok_or("type name declaration has no actual syntax")?;
        Ok(matches!(item.kind, ItemKind::Function { flags, .. } if flags.asynchronous))
    }
    fn require_closure(&self, source: NodeKey) -> Result<(), &'static str> {
        match self.syntax(source)? {
            Kind::Closure {
                asynchronous: false,
                ..
            } => Ok(()),
            Kind::Closure { .. } => Err("type name of an async closure is not implemented"),
            _ => Err("type name closure has no closure syntax"),
        }
    }
    /// The closure itself and each closure that holds it inside its owner's body.
    pub(super) fn closure_depth(&self, body: &Body, owner: DefId) -> Result<usize, &'static str> {
        let resolution = &self.report.resolution;
        let scopes = &resolution.scopes;
        let definition = self.definition(owner)?;
        let module = scopes
            .get(definition.scope.0 as usize)
            .ok_or("type name declaration has no actual scope")?
            .module;
        let owner_body = definition
            .node
            .and_then(|node| resolution.node_scopes.get(&(module, node.node)))
            .copied()
            .ok_or("type name closure owner has no body scope")?;
        self.require_closure(body.source)?;
        let own = *resolution
            .node_scopes
            .get(&(module, body.source.node))
            .ok_or("type name closure has no lexical scope")?;
        let frame = scopes
            .get(own.0 as usize)
            .filter(|frame| frame.label_barrier && !frame.barrier)
            .ok_or("type name closure has no closure scope")?;
        let mut chain = Vec::new();
        let mut scope = frame
            .parent
            .ok_or("type name closure is outside its owner")?;
        while scope != owner_body {
            let frame = scopes
                .get(scope.0 as usize)
                .filter(|frame| !frame.barrier && chain.len() < STEPS)
                .ok_or("type name closure is outside its owner's body")?;
            chain.push(scope);
            scope = frame
                .parent
                .ok_or("type name closure is outside its owner")?;
        }
        self.require_plain_body(owner, module, &chain)?;
        let mut depth = 1_usize;
        for enclosing in self.facts.closures.all() {
            if enclosing.owner() != Some(owner) || enclosing.identity == body.identity {
                continue;
            }
            if resolution
                .node_scopes
                .get(&(module, enclosing.source.node))
                .is_some_and(|scope| chain.contains(scope))
            {
                self.require_closure(enclosing.source)?;
                depth = depth.saturating_add(1);
            }
        }
        Ok(depth)
    }
}
