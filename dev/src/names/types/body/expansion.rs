//! Statement macros often emit a prefix and invoke the same macro on
//! the remaining tokens. Check that sequence without nesting body calls.
use super::{Body, Children, NEVER, NodeId, Result, Shape, Site, Syntax, UNIT, Value, closure};

impl Body<'_, '_> {
    pub(super) fn discard_statement(&mut self, inner: Site, value: Value) -> Result<()> {
        let closure_discard = self.checker.typed.closure_count != 0
            && matches!(
                self.shape(value.term).1,
                None | Some(Shape::Closure(..) | Shape::Tuple(..) | Shape::Array(..))
            );
        if let Some(attributes) = &mut self.checker.attributes {
            if attributes.has_type_marks() || closure_discard {
                self.scratch.discards.push((inner, value.term));
            } else {
                attributes.discard(self.checker.graph, &self.checker.references, inner)?;
            }
        }

        Ok(())
    }

    pub(super) fn check_statements(
        &mut self,
        site: Site,
        statements: impl Iterator<Item = NodeId>,
        reachable: bool,
    ) -> Result<(bool, bool)> {
        let mut diverges = false;
        let mut linted = false;
        for node in statements {
            let statement = site.child(node);
            if !self.checker.active(statement) {
                continue;
            }
            if diverges
                && !linted
                && let Some(attributes) = &mut self.checker.attributes
            {
                attributes.unreachable_code(self.checker.graph, statement, false)?;
                linted = true;
            }
            let value = self.expression(statement, None, reachable && !diverges)?;
            diverges |= value.diverges;
        }

        Ok((diverges, linted))
    }

    // An empty tail does not erase statements before it in the same expansion.
    pub(super) fn empty_expansion(&self, mut site: Site) -> bool {
        loop {
            match self.checker.syntax(site) {
                Syntax::Group(next) | Syntax::Attributed(_, _, next) => site = site.child(next),
                Syntax::Expansion(list, Some(next)) if list.is_empty() => site = site.child(next),
                Syntax::Expansion(list, None) => return list.is_empty(),
                _ => return false,
            }
        }
    }

    pub(super) fn expansion_chain(
        &mut self,
        mut site: Site,
        mut statements: Children,
        mut tail: Option<NodeId>,
        mut reachable: bool,
    ) -> Result<Value> {
        let mut parents = Vec::new();
        let mut checked_tail = false;
        loop {
            let arena = &self.checker.graph.modules.file(site.file).arena;
            let mut nodes = arena.children(statements);
            let (next, statement) = if let Some(inner) = tail {
                // A run of wrappers with no statements needs one lookahead.
                if !checked_tail && self.empty_expansion(site.child(inner)) {
                    break;
                }
                (site.child(inner), None)
            } else if let Some(last) = nodes.next_back()
                && self.checker.active(site.child(last))
                && let Syntax::Statement(inner, true) = self.checker.syntax(site.child(last))
            {
                (site.child(inner), Some(site.child(last)))
            } else {
                break;
            };
            let Syntax::Expansion(children, result) = self.checker.syntax(next) else {
                break;
            };
            if !self.checker.active(next) {
                break;
            }
            let (diverges, linted) = self.check_statements(site, nodes, reachable)?;
            if diverges
                && !linted
                && let Some(attrs) = &mut self.checker.attributes
            {
                attrs.unreachable_code(
                    self.checker.graph,
                    statement.unwrap_or(next),
                    statement.is_none(),
                )?;
            }
            reachable &= !diverges;
            checked_tail = statement.is_none() && children.is_empty();
            parents.push((site, statement, diverges, reachable));
            site = next;
            statements = children;
            tail = result;
        }
        let mut value = self.block(site, statements, tail, None, reachable, None)?;
        // Preserve the per-node facts, discard checks, and reachability of
        // the normal expression and statement paths, in inside-out order.
        while let Some((parent, statement, diverges, live)) = parents.pop() {
            self.expansion_effects(site, value, live)?;
            if let Some(statement) = statement {
                self.discard_statement(site, value)?;
                let term = if self.is_never(value.term) {
                    NEVER
                } else {
                    UNIT
                };
                let discarded = self.simple(
                    statement,
                    Value {
                        term: term.into(),
                        ..value
                    },
                );
                self.expansion_effects(statement, discarded, live)?;
                value = if diverges || discarded.diverges {
                    Value::never()
                } else {
                    Value::new(UNIT)
                };
            } else {
                value.diverges |= diverges;
            }
            site = parent;
            let result = self.inline_output_boundary(site, value);
            value = self.simple(site, result);
        }
        Ok(value)
    }

    fn expansion_effects(&mut self, site: Site, value: Value, reachable: bool) -> Result<()> {
        if self.scratch.capture_uses.is_some() {
            self.capture_access(site, value.term, closure::CaptureAccess::Consume)?;
        }
        if self.retain_dependencies && (!reachable || value.diverges) {
            self.scratch.nonproducing.insert(site);
        }
        Ok(())
    }
}
