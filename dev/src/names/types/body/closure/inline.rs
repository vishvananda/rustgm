use super::{
    Abi, BlockFlavor, Body, BodyScratch, Class, ClosureId, HashMap, HashSet, List, Missing,
    PendingAdjustment, PendingLiteral, PendingOp, Region, RegionCoercion, RegionFact, RegionOrigin,
    Result, Shape, Site, Syntax, Term, Terms, TypeId, Types, UnaryOp, Value,
};

#[derive(Clone, Copy)]
pub(in crate::names::types::body) struct InlineOutput {
    pub(super) signature: Term,
    boundary: Term,
    bound: Term,
    witness: Term,
    invocation: Option<Term>,
}

// A closed literal borrow has no pending binding, operator selection,
// callable, or annotation work. Keep its typed uses until the enclosing
// body opens the result and recycle the general inference workspace.
pub(super) struct BorrowFacts {
    nodes: Vec<(Site, Term)>,
    literals: Vec<PendingLiteral>,
    operations: Vec<(Site, PendingOp)>,
    adjustments: Vec<(Site, PendingAdjustment, Term)>,
    coercions: Vec<(Site, Term, Term, RegionCoercion)>,
}

impl BorrowFacts {
    pub(super) fn take(scratch: &mut BodyScratch) -> Self {
        Self {
            nodes: std::mem::take(&mut scratch.nodes),
            literals: std::mem::take(&mut scratch.literals),
            operations: std::mem::take(&mut scratch.operations),
            adjustments: std::mem::take(&mut scratch.adjustments),
            coercions: std::mem::take(&mut scratch.region_coercions),
        }
    }

    pub(super) fn restore(self, scratch: &mut BodyScratch) {
        *scratch = BodyScratch {
            nodes: self.nodes,
            literals: self.literals,
            operations: self.operations,
            adjustments: self.adjustments,
            region_coercions: self.coercions,
            closure_body: true,
            ..BodyScratch::default()
        };
    }
}

impl Body<'_, '_> {
    pub(super) fn is_inline_literal_borrow(&self, root: Site) -> bool {
        self.inline_closure_tail(root).is_some_and(|source| {
            let Syntax::Block(BlockFlavor::Const, statements, Some(tail)) = self.checker.syntax(source)
            else {
                unreachable!();
            };
            let tail = self.transparent(source.child(tail));
            statements.is_empty()
                && matches!(self.checker.syntax(tail), Syntax::Unary(UnaryOp::Borrow, operand)
                    if matches!(self.checker.syntax(self.transparent(tail.child(operand))), Syntax::Literal(_)))
        })
    }

    pub(super) fn inline_closure_tail(&self, mut source: Site) -> Option<Site> {
        loop {
            source = self.transparent(source);
            match self.checker.syntax(source) {
                Syntax::Block(BlockFlavor::Const, ..) => return Some(source),
                Syntax::Block(BlockFlavor::Plain | BlockFlavor::Unsafe, statements, Some(tail))
                    if statements.is_empty() =>
                {
                    source = source.child(tail);
                }
                _ => return None,
            }
        }
    }

    pub(in crate::names::types::body) fn defers_inline_reference(&self) -> bool {
        self.inline_parent.is_some() && self.inferred_inline_output == self.inline_parent
    }

    pub(in crate::names::types::body) fn inline_output_boundary(
        &mut self,
        site: Site,
        value: Value,
    ) -> Value {
        if self.inferred_inline_output != Some(site) || value.diverges {
            return value;
        }
        let regions = self.inline_output_regions(value.term);
        if regions.is_empty() {
            return value;
        }
        let boundary = self.inline_region_view(value.term, &regions, |body, _| {
            body.region_var(site, RegionOrigin::Inference)
        });
        self.scratch
            .region_coercions
            .push((site, value.term, boundary, RegionCoercion::SameShape));
        Value::new(boundary)
    }

    pub(super) fn infer_inline_closure_output(
        &mut self,
        source: Site,
        boundary: Term,
    ) -> Option<InlineOutput> {
        let regions = self.inline_output_regions(boundary);
        if regions.is_empty() {
            return None;
        }
        // The closure's return proof uses a caller-independent lifetime.
        // Its alias remains local to the closure, like the borrow at the
        // initializer boundary.
        self.universal_slots = u32::try_from(regions.len()).ok()?;
        let bound = self.inline_region_view(boundary, &regions, |_, index| Region::Bound {
            depth: 0,
            index,
        });
        let witness = self.inline_region_view(boundary, &regions, |body, index| {
            let witness = body.region_var(source, RegionOrigin::UniversalAlias);
            body.checker.typed.regions.push(RegionFact::equality(
                body.regions.root,
                source,
                witness,
                Region::Bound { depth: 0, index },
            ));
            witness
        });
        self.scratch
            .region_coercions
            .push((source, boundary, witness, RegionCoercion::SameShape));
        Some(InlineOutput {
            signature: self.inline_callable_signature(self.universal_slots, bound),
            boundary,
            bound,
            witness,
            invocation: None,
        })
    }

    pub(super) fn export_inline_closure_output(
        &mut self,
        source: Site,
        id: ClosureId,
        mut output: InlineOutput,
    ) -> Term {
        let lifetimes = self.inline_output_regions(output.bound);
        // The child must prove its inline value can supply any result
        // lifetime. Store that independent capability on the closure.
        // Invocation regions must not become live with the closure local.
        let result = self.inline_region_view(output.bound, &lifetimes, |_, _| Region::Static);
        let invocation = self.inline_region_view(output.bound, &lifetimes, |body, _| {
            body.region_var(source, RegionOrigin::Inference)
        });
        output.invocation = Some(self.inline_callable_signature(0, invocation));
        self.scratch
            .inline_closure_outputs
            .get_or_insert_with(Box::default)
            .insert(id.0, output);
        self.inline_callable_signature(0, result)
    }

    fn inline_output_regions(&self, term: Term) -> Vec<Region> {
        let terms = &self.scratch.terms;
        let types = &self.checker.typed.types;
        if let Some(Shape::Reference(_, region, child)) = terms.shape(types, terms.find_root(term))
        {
            return if closed_referent(terms, types, child) {
                vec![region]
            } else {
                Vec::new()
            };
        }
        let mut work = vec![term];
        let mut visited = HashSet::default();
        let mut seen = HashSet::default();
        let mut regions = Vec::new();
        while let Some(term) = work.pop() {
            let term = terms.find_root(term);
            if !visited.insert(term) {
                continue;
            }
            match terms.shape(types, term) {
                Some(Shape::Reference(_, region, child)) => {
                    // Preserve the referent, including the invariant part
                    // of an exclusive reference.
                    if !closed_referent(terms, types, child) {
                        return Vec::new();
                    }
                    if seen.insert(region) {
                        regions.push(region);
                    }
                }
                Some(Shape::Tuple(list)) => {
                    work.extend(
                        (0..terms.list_len(types, term, list))
                            .rev()
                            .map(|index| terms.list_child(types, term, list, index)),
                    );
                }
                Some(Shape::Array(child, _)) => work.push(child),
                None => {}
                _ if term.concrete().is_some_and(|ty| closed_value(types, ty)) => {}
                _ => return Vec::new(),
            }
        }
        regions
    }

    fn inline_region_view(
        &mut self,
        term: Term,
        regions: &[Region],
        mut open: impl FnMut(&mut Self, u32) -> Region,
    ) -> Term {
        if regions.len() == 1 {
            let replacement = open(self, 0);
            return self.inline_reference_view(term, &|_| replacement, &mut HashMap::default());
        }
        let replacements: HashMap<_, _> = regions
            .iter()
            .enumerate()
            .map(|(index, &region)| (region, open(self, index as u32)))
            .collect();
        self.inline_reference_view(
            term,
            &|region| replacements[&region],
            &mut HashMap::default(),
        )
    }

    fn inline_reference_view(
        &mut self,
        term: Term,
        open: &impl Fn(Region) -> Region,
        known: &mut HashMap<Term, Term>,
    ) -> Term {
        let (term, shape) = self.shape(term);
        if let Some(Shape::Reference(mutable, region, referent)) = shape {
            return self
                .scratch
                .terms
                .defer_structure(Shape::Reference(mutable, open(region), referent), &[]);
        }
        if let Some(&ty) = known.get(&term) {
            return ty;
        }
        let (shape, children) = match shape {
            Some(Shape::Tuple(list)) => {
                let terms = &self.scratch.terms;
                let types = &self.checker.typed.types;
                let mut fields: Vec<_> = (0..terms.list_len(types, term, list))
                    .map(|index| terms.list_child(types, term, list, index))
                    .collect();
                for field in &mut fields {
                    *field = self.inline_reference_view(*field, open, known);
                }
                (Shape::Tuple(List::EMPTY), fields)
            }
            Some(Shape::Array(child, length)) => (
                Shape::Array(self.inline_reference_view(child, open, known), length),
                Vec::new(),
            ),
            _ => return term,
        };
        let view = self.scratch.terms.defer_structure(shape, &children);
        known.insert(term, view);
        view
    }

    fn inline_callable_signature(&mut self, binders: u32, result: Term) -> Term {
        self.scratch.terms.defer_structure(
            Shape::Function {
                binders,
                parameters: List::EMPTY,
                result,
                unsafe_: false,
                abi: Abi::Rust,
                variadic: false,
            },
            &[],
        )
    }

    pub(in crate::names::types::body) fn open_inline_closure_output(
        &mut self,
        source: Site,
        id: ClosureId,
    ) -> Result<Option<Term>> {
        let Some(output) = self
            .scratch
            .inline_closure_outputs
            .as_ref()
            .and_then(|outputs| outputs.get(&id.0).copied())
        else {
            return Ok(None);
        };
        let invocation = output.invocation.ok_or(Missing("invocation"))?;
        // Open the caller's result before closing the initializer's proof.
        // Share the referent equation even if it still needs call context.
        let Some(signature) = self
            .scratch
            .terms
            .finish_known(&mut self.checker.typed.types, invocation)
            .map_err(|failure| self.checker.error(source, failure.message()))?
        else {
            return Ok(Some(invocation));
        };
        self.scratch
            .inline_closure_outputs
            .as_mut()
            .ok_or(Missing("inline closure outputs"))?
            .remove(&id.0);
        for term in [output.bound, output.witness, output.boundary] {
            self.finish_term(term)?;
        }
        Ok(Some(signature.into()))
    }

    pub(in crate::names::types::body) fn finish_inline_closure_outputs(&mut self) -> Result<()> {
        if let Some(outputs) = self.scratch.inline_closure_outputs.take() {
            for output in outputs.into_values() {
                self.scratch
                    .terms
                    .finish_known(&mut self.checker.typed.types, output.boundary)
                    .map_err(|failure| self.checker.error(self.regions.root, failure.message()))?;
            }
        }
        Ok(())
    }
}

fn closed_referent(terms: &Terms, types: &Types, child: Term) -> bool {
    let child = terms.find_root(child);
    child.concrete().is_some_and(|ty| closed_value(types, ty))
        || matches!(
            terms.variable_class(child),
            Some(Class::Integer | Class::Float)
        )
}

fn closed_value(types: &Types, ty: TypeId) -> bool {
    !types.has_regions(ty) && !types.has_parameters(ty)
}
