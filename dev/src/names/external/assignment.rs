use super::{BinaryOp, DefId, Kind, Namespace, Operator, Resolver, Site};

pub(in crate::names) struct AssignmentHeader {
    pub(in crate::names) op: BinaryOp,
    pub(in crate::names) method: DefId,
    pub(in crate::names) parameters: [DefId; 2],
    pub(in crate::names) source: Site,
}

impl Resolver {
    pub(in crate::names) fn record_assignment_operator(&mut self, op: BinaryOp, site: Site) {
        if op != BinaryOp::Assign
            && op.precedence() == crate::syntax::ASSIGNMENT
            && self.graph.expansion.is_some()
            && !self
                .external
                .assignments
                .iter()
                .any(|&(seen, _)| op == seen)
        {
            self.external.assignments.push((op, site));
        }
    }

    pub(super) fn assignment_headers(&mut self) {
        if !self.external.demand.assignment || self.external.assignments.is_empty() {
            return;
        }
        let ops = self.library_scopes().ops;
        for (op, source) in std::mem::take(&mut self.external.assignments) {
            let operator = Operator::Binary(op);
            if self
                .graph
                .operators
                .iter()
                .any(|header| header.operator == operator)
            {
                continue;
            }
            let (trait_name, method_name) = operator.names();
            let header = self.trait_header(ops, trait_name);
            let parameters = [header.subject, self.rhs_parameter(&header)];
            let method = self.synthetic(
                header.members,
                Namespace::Value,
                Kind::Function,
                method_name,
                None,
            );
            self.graph.assignments.push(AssignmentHeader {
                op,
                method,
                parameters,
                source,
            });
        }
    }
}
