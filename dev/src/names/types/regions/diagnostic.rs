use super::{
    ClosureId, DefId, Edge, Function, Graph, HashMap, Node, NodeLink, Predicate, Proof, Region,
    RegionFact, Shape, Site, Syntax, TypeId, TypedCrate, solve, types,
};
use crate::syntax::BlockFlavor;

#[derive(Clone, Copy)]
pub(super) struct Body<'a> {
    typed: &'a TypedCrate,
    owner: DefId,
    links: &'a [(Site, NodeLink)],
    facts: &'a [RegionFact],
}

impl<'a> Body<'a> {
    pub(super) fn new(typed: &'a TypedCrate, function: &Function, facts: &'a [RegionFact]) -> Self {
        let index = function.facts as usize;
        let start = typed.body_facts[index].links as usize;
        let end = typed.body_facts[index + 1].links as usize;
        Self {
            typed,
            owner: function.def,
            links: &typed.links[start..end],
            facts,
        }
    }

    fn bound_signature(self, source: Site) -> Option<TypeId> {
        let def = self
            .links
            .iter()
            .rev()
            .find_map(|&(site, link)| match link {
                NodeLink::Binding(def) if site == source => Some(def),
                _ => None,
            })?;
        match self.typed.types.get(self.typed.definitions[def.index()]?) {
            Shape::Item(_, signature, ..) => Some(signature),
            _ => None,
        }
    }

    fn expression_type(self, site: Site) -> Option<TypeId> {
        self.typed.facts[site.file.index()][site.node.index()]
    }

    fn callable_parameter(self, graph: &Graph, argument: TypeId) -> bool {
        self.typed
            .contracts
            .signatures
            .get(&self.owner)
            .is_some_and(|signature| {
                signature.predicates.iter().any(|&(_, predicate)| {
                    let predicate = match predicate {
                        Predicate::ForAll(id) => self.typed.quantified(id).predicate,
                        predicate => predicate,
                    };
                    matches!(predicate, Predicate::Trait(bound)
                    if bound.subject == argument && graph.call_trait(bound.definition).is_some())
                })
            })
    }
}

impl Proof {
    fn requires_static(&self, region: u32) -> bool {
        if region == 0 {
            return true;
        }
        if !matches!(self.nodes[region as usize], Node::Variable(_)) {
            return false;
        }
        let mut incoming = solve::Predecessors::default();
        incoming.load(self.nodes.len(), &self.requirements);
        let mut found = false;
        incoming
            .visit(0, &self.requirements, |node| found |= node == region)
            .is_ok()
            && found
    }

    fn capture_static_cause(
        &self,
        facts: Body<'_>,
        graph: &Graph,
        body: Site,
        cause: Site,
        edge: Edge,
    ) -> Option<Site> {
        if !matches!(self.nodes[edge.longer as usize], Node::Universal(_)) {
            return None;
        }
        if let Some(function) = facts.typed.closure_body(facts.owner)
            && let Syntax::Unary(
                crate::syntax::UnaryOp::Borrow | crate::syntax::UnaryOp::BorrowMut,
                operand,
            ) = graph.syntax(cause)
        {
            let id = ClosureId::from_symbol(function.def, facts.typed.closure_count)?;
            let env = facts.typed.environment(id)?;
            let slot = env.access(tail(graph, cause.child(operand)))?;
            if !env.fields[slot as usize].owned && self.requires_static(edge.shorter) {
                return Some(function.source);
            }
        }
        let call = tail(graph, body);
        let Syntax::Call(_, arguments) = graph.syntax(call) else {
            return None;
        };
        let types = &facts.typed.types;
        let mut walk = types::Walk::default();
        let result = facts.expression_type(call)?;
        if !matches!(types.get(result), Shape::Reference(_, Region::Static, _))
            && !walk.any_free_region(facts.typed, result, |region| {
                self.resolve(region) == Some(edge.shorter)
            })
        {
            return None;
        }
        let file = graph.modules.file(call.file);
        let mut origins = file.arena.children(arguments).filter_map(|node| {
            if !file.configuration.is_active(node) {
                return None;
            }
            let operand = call.child(node);
            let actual = facts.expression_type(tail(graph, operand))?;
            let leaf = types.callable_leaf(actual);
            let Shape::Closure(id, signature, ..) = types.get(leaf) else {
                return None;
            };
            if leaf == actual || facts.typed.environment(id)?.owner != body {
                return None;
            }
            let Shape::Function { result, .. } = types.get(signature) else {
                unreachable!()
            };
            let span = file.span(operand.node);
            let failed = file.span(cause.node);
            if cause != call
                && cause != body
                && !(span.start <= failed.start && failed.end <= span.end)
            {
                return None;
            }
            walk.any_free_region(facts.typed, result, |region| match region {
                Region::Bound { depth: 1, index } => {
                    self.resolve(Region::Bound { depth: 0, index }) == Some(edge.longer)
                }
                Region::Bound { .. } => false,
                region => self.resolve(region) == Some(edge.longer),
            })
            .then_some(facts.typed.closure_body(id.symbol())?.source)
        });
        let origin = origins.next()?;
        (origins.all(|other| other == origin) && self.requires_static(edge.shorter))
            .then_some(origin)
    }

    fn closure_pointer_result_cause(
        &self,
        facts: Body<'_>,
        graph: &Graph,
        body: Site,
        cause: Site,
        edge: Edge,
    ) -> Option<Site> {
        if edge.shorter != 0 || !matches!(self.nodes[edge.longer as usize], Node::Universal(_)) {
            return None;
        }
        let Syntax::Block(_, statements, _) = graph.syntax(body) else {
            return None;
        };
        let file = graph.modules.file(body.file);
        let value = file.arena.children(statements).find_map(|node| {
            let statement = graph.unwrapped(body.child(node))?;
            let Syntax::Let {
                ty: Some(ty),
                value: Some(value),
                ..
            } = graph.syntax(statement)
            else {
                return None;
            };
            (statement.child(ty) == cause).then(|| tail(graph, statement.child(value)))
        })?;
        let Syntax::Closure { .. } = graph.syntax(value) else {
            return None;
        };
        let types = &facts.typed.types;
        let projected_pointer = facts.facts.iter().any(|fact| {
            let RegionFact::Coercion {
                source, expected, ..
            } = *fact
            else {
                return false;
            };
            source == value
                && matches!(types.get(expected), Shape::Function { binders: 1.., result, .. }
                if types.contains_projection(result))
        });
        if !projected_pointer {
            return None;
        }
        let Shape::Closure(id, ..) = types.get(facts.expression_type(value)?) else {
            return None;
        };
        Some(tail(graph, facts.typed.closure_body(id.symbol())?.body))
    }

    fn captured_return_cause(
        &self,
        facts: Body<'_>,
        graph: &Graph,
        body: Site,
        cause: Site,
        failed: Edge,
    ) -> Option<Site> {
        let function = facts.typed.closure_body(facts.owner)?;
        if cause != tail(graph, body) {
            return None;
        }
        let id = ClosureId::from_symbol(function.def, facts.typed.closure_count)?;
        let types = &facts.typed.types;
        let Shape::Function { result, .. } = types.get(function.signature) else {
            unreachable!()
        };
        if !matches!(types.get(result), Shape::Reference(_, Region::Static, _)) {
            return None;
        }
        let env = facts.typed.environment(id)?;
        if let Syntax::Unary(
            crate::syntax::UnaryOp::Borrow | crate::syntax::UnaryOp::BorrowMut,
            operand,
        ) = graph.syntax(cause)
            && let Some(slot) = env.access(tail(graph, cause.child(operand)))
            && !env.fields[slot as usize].owned
        {
            return Some(function.source);
        }
        if failed.shorter != 0 || !(2..self.universals + 2).contains(&failed.longer) {
            return None;
        }
        let region = Region::Bound {
            depth: 0,
            index: failed.longer - 2,
        };
        let origin = env.captured_reference(types, region)?;
        // The child proof names its external capture as a universal. The
        // forming body owns the underlying borrow and its source location.
        let borrowed = facts.typed.regions.iter().find_map(|fact| {
            if fact.body() != env.owner {
                return None;
            }
            let source = match *fact {
                RegionFact::Variable { source, region, .. } if region == origin => source,
                RegionFact::Coercion { source, expected, .. }
                    if matches!(types.get(expected), Shape::Reference(_, region, _) if region == origin) => source,
                _ => return None,
            };
            matches!(graph.syntax(source), Syntax::Unary(crate::syntax::UnaryOp::Borrow | crate::syntax::UnaryOp::BorrowMut, _))
                .then_some(source)
        });
        Some(borrowed.unwrap_or(function.source))
    }

    fn callable_return_boundary(
        &self,
        facts: Body<'_>,
        graph: &Graph,
        body: Site,
        cause: Site,
        edge: Edge,
    ) -> bool {
        let result = tail(graph, body);
        let types = &facts.typed.types;
        let Some(result_ty) = facts.expression_type(result) else {
            return false;
        };
        if !types.has_regions(result_ty) {
            return false;
        }
        let file = graph.modules.file(body.file);
        // A resumed closure reports the same result requirement from
        // the closure expression that an immediate call reports from
        // the invocation. Both constrain the enclosing return type.
        if (cause == result || matches!(graph.syntax(cause), Syntax::Closure { .. }))
            && let Syntax::Call(callee, arguments) = graph.syntax(result)
            && !file
                .arena
                .children(arguments)
                .any(|node| file.configuration.is_active(node))
            && facts
                .expression_type(tail(graph, result.child(callee)))
                .is_some_and(|ty| {
                    if let Shape::Closure(id, ..) = types.get(ty)
                        && let Some(closure) = facts.typed.closure_body(id.symbol())
                    {
                        let returned = tail(graph, closure.body);
                        (cause == result || cause == closure.source)
                            && matches!(
                                graph.syntax(returned),
                                Syntax::Block(BlockFlavor::Const, ..)
                            )
                    } else {
                        cause == result && facts.callable_parameter(graph, ty)
                    }
                })
        {
            return true;
        }
        let callable_operand = if let Syntax::Field(base, _) = graph.syntax(result) {
            let call = tail(graph, result.child(base));
            let locate = |node| file.span(node);
            let span = locate(cause.node);
            matches!(graph.syntax(call), Syntax::Call(_, arguments)
            if file.arena.children(arguments).filter(|&node| file.configuration.is_active(node)).any(|node| {
                let operand = locate(node);
                operand.start <= span.start && span.end <= operand.end
                    && facts.expression_type(tail(graph, call.child(node)))
                        .is_some_and(|ty| facts.callable_parameter(graph, ty))
            }))
        } else {
            false
        };
        if !callable_operand {
            return false;
        }
        let mut walk = types::Walk::default();
        let supplies_result = |region| self.resolve(region) == Some(edge.shorter);
        walk.any_free_region(facts.typed, result_ty, supplies_result)
            || facts.facts.iter().any(|fact| {
                matches!(*fact, RegionFact::Coercion { source, actual, .. }
                    if source == result && walk.any_free_region(facts.typed, actual, supplies_result))
            })
    }

    fn callable_object_cause(&self, facts: Body<'_>, cause: Site, failed: Edge) -> Option<Site> {
        let types = &facts.typed.types;
        if !types.has_object_types() {
            return None;
        }
        let mut walk = types::Walk::default();
        if failed.longer == 1 && matches!(self.nodes[failed.shorter as usize], Node::Variable(_)) {
            let demands: crate::fasthash::HashSet<_> = self
                .causes
                .iter()
                .zip(&self.requirements)
                .filter_map(|(&cause, edge)| {
                    (edge.longer == failed.shorter && edge.shorter == 0).then_some(cause)
                })
                .collect();
            return facts.links.iter().find_map(|&(site, link)| {
                let NodeLink::ObjectConversion(application) = link else {
                    return None;
                };
                if !demands.contains(&site) {
                    return None;
                }
                let &[source, target] = types.lists.get(application) else {
                    unreachable!()
                };
                (matches!(types.get(types.callable_leaf(source)), Shape::Closure(..))
                    && matches!(types.get(target), Shape::Object(Region::Static, _))
                    && walk.any_free_region(facts.typed, source, |region| {
                        self.resolve(region) == Some(failed.shorter)
                    }))
                .then_some(site)
            });
        }
        facts.links.iter().find_map(|&(site, link)| {
            let NodeLink::ObjectConversion(application) = link else {
                return None;
            };
            if site != cause {
                return None;
            }
            let source = types.lists.get(application)[0];
            let Shape::Closure(id, signature, ..) = types.get(types.callable_leaf(source)) else {
                return None;
            };
            let Shape::Function { result, .. } = types.get(signature) else {
                unreachable!()
            };
            if !walk.any_free_region(facts.typed, result, |region| {
                let region = match region {
                    Region::Bound { depth: 1, index } => Region::Bound { depth: 0, index },
                    Region::Bound { .. } => return false,
                    region => region,
                };
                self.resolve(region) == Some(failed.longer)
            }) {
                return None;
            }
            Some(facts.typed.closure_body(id.symbol())?.source)
        })
    }

    fn object_annotation_cause(
        &self,
        facts: Body<'_>,
        graph: &Graph,
        annotation: Site,
        failed: Edge,
    ) -> Option<Site> {
        let types = &facts.typed.types;
        if !types.has_object_types()
            || !matches!(
                graph.syntax(annotation),
                Syntax::Applied(..) | Syntax::Type(..) | Syntax::Path(..)
            )
        {
            return None;
        }
        // Object formation keeps its own requirement. If a virtual call
        // repeats the same debt, the call gives the more specific span.
        self.causes
            .iter()
            .zip(&self.requirements)
            .find_map(|(&site, &edge)| {
                if edge != failed || site.file != annotation.file {
                    return None;
                }
                let (Syntax::MethodCall(receiver, ..) | Syntax::GenericMethodCall(receiver, ..)) =
                    graph.syntax(site)
                else {
                    return None;
                };
                let ty = facts.expression_type(site.child(receiver))?;
                let subject = match types.get(ty) {
                    Shape::Reference(_, _, subject) => subject,
                    _ => ty,
                };
                matches!(types.get(subject), Shape::Object(..)).then_some(site)
            })
    }

    pub(super) fn closure_call_cause(
        &self,
        facts: Body<'_>,
        graph: &Graph,
        body: Site,
        failed: usize,
    ) -> Option<Site> {
        let call = tail(graph, body);
        let Syntax::Call(callee, arguments) = graph.syntax(call) else {
            return None;
        };
        if ![body, call].contains(&self.causes[failed]) {
            return None;
        }
        let edge = self.requirements[failed];
        let types = &facts.typed.types;
        let callee = tail(graph, call.child(callee));
        if !matches!(
            types.get(facts.expression_type(callee)?),
            Shape::Closure(..)
        ) {
            return None;
        }
        let mut walk = types::Walk::default();
        let result = facts.expression_type(call)?;
        let supplies_region = |region| self.resolve(region) == Some(edge.longer);
        if !walk.any_free_region(facts.typed, result, supplies_region) {
            return None;
        }
        let file = graph.modules.file(call.file);
        let mut operands = file
            .arena
            .children(arguments)
            .filter(|&node| file.configuration.is_active(node))
            .filter_map(|node| {
                let source = call.child(node);
                let ty = facts.expression_type(source)?;
                walk.any_free_region(facts.typed, ty, supplies_region)
                    .then_some(source)
            });
        // A unique operand supplying the rejected region identifies the
        // source of this result requirement.
        let operand = operands.next()?;
        (operands.next().is_none() && !walk.exhausted).then_some(operand)
    }

    pub(super) fn return_tuple_failure(
        &mut self,
        crate_data: &TypedCrate,
        function: &super::super::Function,
        graph: &Graph,
        failed: usize,
    ) -> usize {
        let types = &crate_data.types;
        let Shape::Function { result, .. } = types.get(function.signature) else {
            return failed;
        };
        if !matches!(types.get(result), Shape::Tuple(..)) {
            return failed;
        }
        let cause = self.causes[failed];
        let body = function.body;
        if cause.file != body.file || cause == body {
            return failed;
        }
        let file = graph.modules.file(body.file);
        let span = file.span(cause.node);
        let enclosed = |node| {
            let outer = file.span(node);
            outer.start <= span.start && span.end <= outer.end
        };
        let mut returned = tail(graph, body);
        if (!matches!(graph.syntax(returned), Syntax::Tuple(..)) || !enclosed(returned.node))
            && let Syntax::Block(_, statements, _) = graph.syntax(body)
            && let Some(statement) = file.arena.children(statements).find(|&node| enclosed(node))
            && let Syntax::Statement(expression, _) = graph.syntax(body.child(statement))
            && matches!(
                graph.syntax(body.child(expression)),
                Syntax::Return(Some(_))
            )
        {
            returned = tail(graph, body.child(expression));
        }
        let Syntax::Tuple(elements) = graph.syntax(returned) else {
            return failed;
        };
        let fields: Vec<_> = file
            .arena
            .children(elements)
            .filter(|&node| file.configuration.is_active(node))
            .map(|node| file.span(node))
            .collect();
        if fields.len() < 2 || fields.windows(2).any(|pair| pair[0].end > pair[1].start) {
            return failed;
        }
        let field = |index: usize| {
            let site = self.causes[index];
            if site.file != body.file {
                return None;
            }
            let span = file.span(site.node);
            let position = fields.partition_point(|field| field.end <= span.start);
            fields
                .get(position)
                .filter(|field| field.start <= span.start && span.end <= field.end)?;
            Some(position)
        };
        if field(failed).is_none_or(|index| index + 1 == fields.len()) {
            return failed;
        }
        // Returning a tuple relates its fields in result comparison order.
        // Preserve the source of each edge and prioritize a later field only
        // when that field also fails the complete region proof.
        let rank = |index: u32| (std::cmp::Reverse(field(index as usize)), index);
        match self.solver.check_ordered(
            &self.nodes,
            &self.assumptions,
            &self.requirements,
            |left, right| {
                if rank(left) <= rank(right) {
                    left
                } else {
                    right
                }
            },
            None,
        ) {
            Err(solve::Failure::Edge(index)) => index,
            _ => failed,
        }
    }

    fn repeated_result_region(&self, facts: Body<'_>, body: Site, edge: Edge) -> bool {
        let types = &facts.typed.types;
        let mut equivalent = None;
        for &fact in facts.facts {
            let RegionFact::Coercion {
                source,
                actual,
                expected,
                ..
            } = fact
            else {
                continue;
            };
            if source != body {
                continue;
            }
            let (Shape::Projection(left, _, _, actual), Shape::Projection(right, _, _, expected)) =
                (types.get(actual), types.get(expected))
            else {
                continue;
            };
            if left != right {
                continue;
            }
            let actual = types.arguments.family_arguments(actual).0;
            let expected = types.arguments.family_arguments(expected).0;
            let mut previous = None;
            for (&actual, &expected) in types
                .region_lists
                .get(actual)
                .iter()
                .zip(types.region_lists.get(expected))
            {
                if self.resolve(actual) != Some(edge.shorter) {
                    continue;
                }
                let Some(expected) = self.resolve(expected) else {
                    continue;
                };
                if !matches!(
                    self.nodes[expected as usize],
                    Node::Universal(_) | Node::Static
                ) {
                    continue;
                }
                if let Some(first) = previous
                    && first != expected
                    && (first == edge.longer || expected == edge.longer)
                {
                    let equivalent = equivalent.get_or_insert_with(|| {
                        solve::equivalent_regions(self.nodes.len(), &self.assumptions, &[])
                    });
                    if equivalent[first as usize] != equivalent[expected as usize] {
                        return true;
                    }
                }
                previous = Some(expected);
            }
        }
        false
    }

    pub(super) fn projected_call_cause(
        &self,
        facts: Body<'_>,
        graph: &Graph,
        body: Site,
        failed: usize,
    ) -> Option<Site> {
        let types = &facts.typed.types;
        if !types.has_projection_members() {
            return None;
        }
        let result = tail(graph, body);
        let Syntax::Call(callee, arguments) = graph.syntax(result) else {
            return None;
        };
        let callee = tail(graph, result.child(callee));
        if ![result, callee, body].contains(&self.causes[failed]) {
            return None;
        }
        let edge = self.requirements[failed];
        let file = graph.modules.file(result.file);
        let args = || {
            file.arena
                .children(arguments)
                .filter(|&node| file.configuration.is_active(node))
        };
        let projection = self.type_projections.as_ref().and_then(|projections| {
            projections
                .iter()
                .find_map(|(&ty, &node)| (node == edge.longer).then_some(ty))
        });
        if let Some(projection) = projection {
            let Shape::Projection(member, ..) = types.get(projection) else {
                return None;
            };
            if !types.projection_has_written_outlives(member) {
                return None;
            }
            let arguments: HashMap<_, _> = args()
                .map(|node| {
                    let operand = result.child(node);
                    (tail(graph, operand), operand)
                })
                .collect();
            let mut operands = facts.links.iter().filter_map(|&(site, link)| {
                let NodeLink::Binding(def) = link else {
                    return None;
                };
                if facts.typed.definitions[def.index()] != Some(projection) {
                    return None;
                }
                arguments.get(&site).copied()
            });
            let operand = operands.next()?;
            return operands.all(|other| other == operand).then_some(operand);
        }
        if !matches!(self.nodes[edge.shorter as usize], Node::Static) {
            return None;
        }
        let signature = facts.bound_signature(callee)?;
        let Shape::Function {
            parameters,
            result: output,
            ..
        } = types.get(signature)
        else {
            return None;
        };
        if !matches!(types.get(output), Shape::Projection(..)) {
            return None;
        }
        // A closed application can give the input and the result the same
        // region before coercion. The written signature identifies the sole
        // operand supplying the projected result in that case.
        let mut inputs = types
            .lists
            .get(parameters)
            .iter()
            .zip(args())
            .filter(|&(&input, _)| input == output);
        let (_, operand) = inputs.next()?;
        inputs.next().is_none().then_some(result.child(operand))
    }

    pub(super) fn outlives_cause(
        &self,
        graph: &Graph,
        body: Site,
        failed: usize,
        facts: Option<Body<'_>>,
    ) -> Site {
        let crate_data = facts.map(|facts| facts.typed);
        let cause = self.causes[failed];
        let failed = self.requirements[failed];
        let file = graph.modules.file(body.file);
        if body.file != cause.file {
            return cause;
        }
        if let Some(source) =
            facts.and_then(|facts| self.captured_return_cause(facts, graph, body, cause, failed))
        {
            return source;
        }
        if let Some(source) = facts
            .and_then(|facts| self.closure_pointer_result_cause(facts, graph, body, cause, failed))
        {
            return source;
        }
        if facts
            .is_some_and(|facts| self.callable_return_boundary(facts, graph, body, cause, failed))
        {
            // The invocation supplied the lifetime in its declared result.
            // The error is the restriction imposed by this return boundary.
            return body;
        }
        if let Syntax::If(_, then, Some(otherwise)) = graph.syntax(body)
            && facts.is_some_and(|facts| facts.typed.closure_body(facts.owner).is_some())
            && cause == tail(graph, body.child(then))
        {
            let last = tail(graph, body.child(otherwise));
            if self
                .causes
                .iter()
                .zip(&self.requirements)
                .any(|(&source, &edge)| source == last && edge == failed)
            {
                return last;
            }
        }
        if let Some(source) =
            facts.and_then(|facts| self.callable_object_cause(facts, cause, failed))
        {
            return source;
        }
        if let Some(source) =
            facts.and_then(|facts| self.object_annotation_cause(facts, graph, cause, failed))
        {
            return source;
        }
        if let Some(source) =
            facts.and_then(|facts| self.capture_static_cause(facts, graph, body, cause, failed))
        {
            return source;
        }
        if cause != body
            && facts.is_some_and(|facts| self.repeated_result_region(facts, body, failed))
        {
            // An invariant family result uses one inferred slot in multiple
            // positions. The result comparison makes that input inconsistent.
            return body;
        }
        if matches!(
            graph.syntax(cause),
            Syntax::MethodCall(..) | Syntax::GenericMethodCall(..)
        ) && facts.is_some_and(|facts| {
            let types = &facts.typed.types;
            types.has_projection_members()
                && facts
                    .bound_signature(cause)
                    .is_some_and(|signature| types.contains_projection(signature))
        }) && let Some(alternate) = self.direct_join_branch(graph, cause, failed)
        {
            return alternate;
        }
        if crate_data
            .and_then(|crate_data| crate_data.traits.constants.as_deref())
            .is_some_and(|constants| constants.contains_use(cause))
            && tail(graph, body) == cause
        {
            // A selected constant returned by the body carries both its
            // application requirements and the lifetime of the return value.
            return body;
        }
        if matches!(graph.syntax(cause), Syntax::Bound(..)) {
            // Different written bounds can require the same well-formedness
            // edge. Report the last bound that still imposes the requirement.
            if let Some(site) =
                self.causes
                    .iter()
                    .zip(&self.requirements)
                    .rev()
                    .find_map(|(&site, edge)| {
                        (site.file == cause.file
                            && edge.longer == failed.longer
                            && edge.shorter == failed.shorter
                            && matches!(graph.syntax(site), Syntax::Bound(..)))
                        .then_some(site)
                    })
            {
                return site;
            }
        }
        if matches!(self.nodes[failed.shorter as usize], Node::Variable(_))
            && let Some(site) =
                self.causes
                    .iter()
                    .zip(&self.requirements)
                    .find_map(|(&site, edge)| {
                        // Match ergonomics can borrow the scrutinee before the
                        // actual capture. Point at the binding that borrows it.
                        (edge.longer == failed.shorter
                            && matches!(graph.syntax(site), Syntax::Binding { .. }))
                        .then_some(site)
                    })
        {
            return site;
        }
        if cause == body
            && graph.auto_markers.is_some()
            && matches!(self.nodes[failed.shorter as usize], Node::Variable(_))
        {
            // A marker's selected impl can require an inferred operand
            // lifetime to be static. Name the use imposing that requirement
            // when the body-level input relation is the edge that fails.
            let mut demands =
                self.requirements
                    .iter()
                    .zip(&self.causes)
                    .filter_map(|(edge, &site)| {
                        (site != body
                            && site.file == body.file
                            && edge.longer == failed.shorter
                            && edge.shorter == 0)
                            .then_some(site)
                    });
            if let Some(site) = demands.next()
                && demands.all(|other| other == site)
            {
                return site;
            }
        }
        let span = file.span(cause.node);
        let mut result = tail(graph, body);
        if cause == body && matches!(graph.syntax(result), Syntax::Closure { .. }) {
            // A returned closure's environment is formed at the closure
            // expression. A body-level outlives constraint uses that site.
            return result;
        }
        if cause == body
            && let Some(crate_data) =
                crate_data.filter(|crate_data| crate_data.types.has_object_types())
            && let Syntax::MethodCall(receiver, ..) | Syntax::GenericMethodCall(receiver, ..) =
                graph.syntax(result)
            && let Some(ty) = crate_data.facts[body.file.index()][receiver.index()]
            && matches!(crate_data.types.get(ty), Shape::Reference(_, _, subject)
                if matches!(crate_data.types.get(subject), Shape::Object(..)))
        {
            return result.child(receiver);
        }
        if crate_data.is_some()
            && cause == body
            && let Syntax::Call(callee, _) = graph.syntax(result)
        {
            // The input coercion and projected application can impose the
            // same edge. Point at the operand supplying that input.
            let callee = file.span(callee);
            let invocation = file.span(result.node);
            if let Some(operand) =
                self.causes
                    .iter()
                    .zip(&self.requirements)
                    .find_map(|(&site, edge)| {
                        if site.file != body.file || *edge != failed {
                            return None;
                        }
                        let operand = file.span(site.node);
                        (callee.end <= operand.start && operand.end <= invocation.end)
                            .then_some(site)
                    })
            {
                return operand;
            }
        }
        let mut fields = Vec::new();
        while let Syntax::Field(base, name) = graph.syntax(result) {
            let Ok(index) = file.source.spelling(name).parse::<usize>() else {
                return cause;
            };
            fields.push(index);
            result = tail(graph, result.child(base));
        }
        if fields.is_empty() {
            return cause;
        }
        let Syntax::Call(_, arguments) = graph.syntax(result) else {
            return cause;
        };
        for arg in file.arena.children(arguments) {
            let enclosing = file.span(arg);
            if enclosing.start > span.start || span.end > enclosing.end {
                continue;
            }
            let mut selected = tail(graph, result.child(arg));
            for &field in fields.iter().rev() {
                let Syntax::Tuple(elements) = graph.syntax(selected) else {
                    return cause;
                };
                let Some(element) = file
                    .arena
                    .children(elements)
                    .filter(|&node| file.configuration.is_active(node))
                    .nth(field)
                else {
                    return cause;
                };
                selected = tail(graph, selected.child(element));
            }
            // Several inputs can impose the same edge after callable
            // lifetime inference. Use the selected tuple element's span
            // when it supplied the very same failed requirement.
            if self
                .causes
                .iter()
                .zip(&self.requirements)
                .any(|(&source, edge)| {
                    source == selected
                        && edge.longer == failed.longer
                        && edge.shorter == failed.shorter
                })
            {
                return selected;
            }
            break;
        }
        cause
    }

    fn direct_join_branch(&self, graph: &Graph, cause: Site, failed: Edge) -> Option<Site> {
        let otherwise = self
            .causes
            .iter()
            .zip(&self.requirements)
            .find_map(|(&site, edge)| {
                if site.file != cause.file || edge.longer != failed.shorter {
                    return None;
                }
                let Syntax::If(_, then, Some(otherwise)) = graph.syntax(site) else {
                    return None;
                };
                (tail(graph, site.child(then)) == cause).then_some(site.child(otherwise))
            })?;
        // The independent branch imposes the very same failed requirement.
        let operand = tail(graph, otherwise);
        self.causes
            .iter()
            .zip(&self.requirements)
            .any(|(&site, &edge)| site == operand && edge == failed)
            .then_some(otherwise)
    }
}

pub(in crate::names::types) fn tail(graph: &Graph, mut site: Site) -> Site {
    loop {
        let (Syntax::Group(next)
        | Syntax::Attributed(_, _, next)
        | Syntax::Return(Some(next))
        | Syntax::Block(BlockFlavor::Plain, _, Some(next))
        | Syntax::Expansion(_, Some(next))) = graph.syntax(site)
        else {
            return site;
        };
        site = site.child(next);
    }
}

pub(in crate::names::types) fn tail_call_operand(
    graph: &Graph,
    body: Site,
    operand: Site,
) -> Option<Site> {
    let invocation = tail(graph, body);
    let (Syntax::Call(_, arguments)
    | Syntax::MethodCall(_, _, arguments)
    | Syntax::GenericMethodCall(_, _, arguments)) = graph.syntax(invocation)
    else {
        return None;
    };
    let file = graph.modules.file(invocation.file);
    file.arena
        .children(arguments)
        .any(|node| {
            file.configuration.is_active(node) && tail(graph, invocation.child(node)) == operand
        })
        .then_some(invocation)
}
