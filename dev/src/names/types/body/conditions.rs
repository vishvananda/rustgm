use super::super::patterns::Condition;
use super::{BOOL, BinaryOp, Body, Missing, Result, Site, Syntax, Value};

impl Body<'_, '_> {
    pub(super) fn has_pattern_condition(&mut self, mut site: Site) -> bool {
        loop {
            site = self.transparent(site);
            match self.checker.syntax(site) {
                Syntax::LetCondition(..) => {
                    self.scratch.condition_search.clear();
                    return true;
                }
                Syntax::Binary(op, left, right) if op.kind == BinaryOp::And => {
                    // Visit the right operand first so a flat chain keeps
                    // just one pending site while discovering its kind.
                    self.scratch.condition_search.push(site.child(left));
                    site = site.child(right);
                }
                _ => {
                    let Some(next) = self.scratch.condition_search.pop() else {
                        return false;
                    };
                    site = next;
                }
            }
        }
    }

    pub(super) fn pattern_condition(&mut self, mut site: Site, reachable: bool) -> Result<Value> {
        let base = self.scratch.condition_operands.len();
        while let Syntax::Binary(op, left, right) = self.checker.syntax(site) {
            if op.kind != BinaryOp::And {
                break;
            }
            self.checker.typed.patterns.chains.push(site);
            self.scratch
                .condition_operands
                .push((site, site.child(right)));
            site = site.child(left);
        }
        let mut value = match self.checker.syntax(site) {
            Syntax::Group(inner)
            | Syntax::Attributed(_, _, inner)
            | Syntax::Expansion(_, Some(inner))
                if self.has_pattern_condition(site.child(inner)) =>
            {
                let value = self.pattern_condition(site.child(inner), reachable)?;
                self.simple(site, value)
            }
            Syntax::LetCondition(pattern, input) => {
                self.checker.typed.patterns.chains.push(site);
                let input = site.child(input);
                let demand = self.begin_binding_demand(input, |body| {
                    body.checker.binds_by_mutable_reference(site.child(pattern))
                });
                let value = self.expression_in_context(input, None, reachable, true)?;
                if let Some(scope) = demand {
                    self.finish_place_demand(scope, true)?;
                }
                let ty = self.scrutinee_type(input, value)?;
                self.capture_place_access(input, ty, super::closure::CaptureAccess::Read)?;
                let pattern = self.select_pattern(site.child(pattern), ty, Some(input))?;
                if !reachable {
                    self.checker.dead_places.pattern(input, pattern, false);
                }
                self.checker.typed.patterns.conditions.push(Condition {
                    source: site,
                    input,
                    pattern,
                    otherwise: None,
                });
                self.simple(
                    site,
                    Value {
                        term: BOOL.into(),
                        diverges: value.diverges,
                    },
                )
            }
            _ => self.expect(site, BOOL.into(), site, reachable)?,
        };
        while self.scratch.condition_operands.len() > base {
            let (site, right) = self
                .scratch
                .condition_operands
                .pop()
                .ok_or(Missing("condition operand"))?;
            self.pattern_condition(right, reachable && !value.diverges)?;
            value = self.simple(
                site,
                Value {
                    term: BOOL.into(),
                    diverges: value.diverges,
                },
            );
        }
        Ok(value)
    }
}
