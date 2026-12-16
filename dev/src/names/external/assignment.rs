use super::{BinaryOp, DefId, Key, Kind, Namespace, Operator, Resolver, Site};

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
        if !(self.external.has_closures || self.external.has_reference_syntax)
            || self.external.assignments.is_empty()
        {
            return;
        }
        self.init_library();
        let ops = self.external.ops.unwrap();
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
            let (owner, parameters) = self.trait_header(
                ops,
                trait_name,
                &["Self", "Rhs"],
                &[(method_name, Namespace::Value, Kind::Function)],
            );
            let lookup = |scope, name, namespace| {
                let name = self.graph.names.find(name).unwrap();
                self.graph
                    .binding(Key {
                        context: 0,
                        scope,
                        namespace,
                        name,
                    })
                    .unwrap()
                    .def
            };
            let method = lookup(
                self.graph.def(owner).members.unwrap(),
                method_name,
                Namespace::Value,
            );
            let parameters = ["Self", "Rhs"].map(|name| lookup(parameters, name, Namespace::Type));
            self.graph.assignments.push(AssignmentHeader {
                op,
                method,
                parameters,
                source,
            });
        }
    }
}
