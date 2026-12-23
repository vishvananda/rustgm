use super::super::{BinaryOp, Operation, PendingOp};
use super::{Argument, Body, Class, HashSet, Predicate, Result, Shape, Site, Term};
use crate::names::types::declarations::generics::substitute::Substitute;

impl Body<'_, '_> {
    // Use the original inference terms while the bounds can still
    // constrain literals. Final formation checks every predicate again
    // on the completed application, including ambiguous candidates.
    pub(in crate::names::types::body) fn infer_nominal_inputs(&mut self) -> Result<()> {
        if !self.checker.generics.has_nominal_traits() {
            return Ok(());
        }
        let mut seen = HashSet::default();
        let unconstrained = HashSet::default();
        let mut operators = HashSet::default();
        // Operator operands can have different types. A write, pattern
        // or array element instead directly constrains a field.
        for (_, op) in &self.scratch.operations {
            if let PendingOp::Known(
                Operation::Binary(_, left, right) | Operation::AssignProject(_, left, right),
            ) = op
                && !matches!(
                    op,
                    PendingOp::Known(Operation::AssignProject(BinaryOp::Assign, _, _))
                )
            {
                for &arg in [left, right] {
                    let root = self.scratch.terms.find_root(arg);
                    if self.scratch.terms.variable_class(root).is_some() {
                        operators.insert(root);
                    }
                }
            }
        }
        let local_count = self.scratch.local_types.len();
        let annotation_count = self.scratch.annotations.len();
        let item_count = self.scratch.generic_items.len();
        for index in 0..item_count + annotation_count + local_count {
            let (site, term) = if index < item_count {
                self.scratch.generic_items[index]
            } else if index < item_count + annotation_count {
                self.scratch.annotations[index - item_count]
            } else {
                let (def, term) = self.scratch.local_types[index - item_count - annotation_count];
                if self.checker.graph.def(def).kind != super::Kind::Parameter {
                    continue;
                }
                (self.regions.root, term)
            };
            let root = self.scratch.terms.find_root(term);
            if root.concrete().is_some() || !seen.insert(root) {
                continue;
            }
            let types = &self.checker.typed.types;
            let terms = &mut self.scratch.terms;
            let inputs = match terms.shape(types, root) {
                Some(Shape::Item(_, _, list, _)) => {
                    let mut inputs = vec![root];
                    inputs.extend(terms.deferred_arguments(list).iter().filter_map(
                        |arg| match *arg {
                            Argument::Type(arg) => Some(arg),
                            Argument::Const(_) => None,
                        },
                    ));
                    inputs
                }
                Some(
                    Shape::Aggregate(..)
                    | Shape::Reference(..)
                    | Shape::Tuple(_)
                    | Shape::Function { .. }
                    | Shape::Array(..),
                ) => terms.open_terms(types, root),
                _ => continue,
            };
            for item in inputs {
                if item == root || seen.insert(item) {
                    let constructor = index < item_count && item == root;
                    self.infer_nominal_arguments(
                        site,
                        item,
                        if constructor {
                            &unconstrained
                        } else {
                            &operators
                        },
                    )?;
                }
            }
        }
        Ok(())
    }

    // At a closure boundary only the signature needs to be settled.
    // Scanning the enclosing body's operations here would repeat that
    // work for each closure in the same body.
    pub(in crate::names::types::body) fn infer_closure_nominals(
        &mut self,
        source: Site,
        signature: Term,
    ) -> Result<()> {
        if self.checker.generics.has_nominal_traits() && signature.concrete().is_none() {
            let inputs = self
                .scratch
                .terms
                .open_terms(&self.checker.typed.types, signature);
            let unconstrained = HashSet::default();
            for input in inputs {
                self.infer_nominal_arguments(source, input, &unconstrained)?;
            }
        }
        Ok(())
    }

    // Method lookup has to precede numeric fallback. Only the receiver's
    // own nominal bounds can provide the missing type of the selected field.
    pub(in crate::names::types::body) fn infer_receiver_field(
        &mut self,
        site: Site,
        actual: Term,
    ) -> Result<()> {
        if self.checker.generics.has_nominal_traits()
            && self
                .scratch
                .terms
                .variable_class(self.scratch.terms.find_root(actual))
                .is_some()
            && matches!(
                self.checker.syntax(self.transparent(site)),
                super::Syntax::Field(..)
            )
            && let Some(def) = self.place_definition(site)
            && let Some(&owner) = self.scratch.locals.get(&def)
        {
            self.infer_nominal_arguments(site, owner, &HashSet::default())?;
        }
        Ok(())
    }

    fn infer_nominal_arguments(
        &mut self,
        site: Site,
        item: Term,
        operators: &HashSet<Term>,
    ) -> Result<()> {
        let terms = &self.scratch.terms;
        let item = terms.find_root(item);
        if item.concrete().is_some() {
            return Ok(());
        }
        let typed = &self.checker.typed;
        let (owner, regions, list) = match terms.shape(&typed.types, item) {
            Some(Shape::Aggregate(owner, _, regions, list)) => (owner, regions, list),
            Some(Shape::Item(def, _, list, regions)) => (self.generic_owner(def), regions, list),
            _ => return Ok(()),
        };
        let Some(nominal) = typed.contracts.nominals.get(&owner) else {
            return Ok(());
        };
        let args = terms.deferred_arguments(list);
        if !args.iter().any(|arg| {
            matches!(*arg, Argument::Type(t) if terms.variable_class(terms.find_root(t)).is_some())
        }) {
            return Ok(());
        }
        let mut bounds = Vec::new();
        let mut equalities = Vec::new();
        for &(_, predicate) in &nominal.declared {
            match predicate {
                Predicate::Trait(bound)
                    if let Shape::Parameter(param, _) = typed.types.get(bound.subject)
                        && let Some(Argument::Type(arg)) =
                            self.checker.generics.argument(owner, args, param)
                        && let root = terms.find_root(arg)
                        && (matches!(
                            terms.variable_class(root),
                            Some(Class::Integer | Class::Float)
                        ) && !operators.contains(&root)
                            || root.concrete().is_some()
                                && !typed.types.arguments.get(bound.arguments).is_empty()) =>
                {
                    bounds.push(bound);
                }
                Predicate::ProjectionEq(left, right)
                    if let Shape::Parameter(param, _) = typed.types.get(right)
                        && let Some(Argument::Type(to)) =
                            self.checker.generics.argument(owner, args, param)
                        && terms.variable_class(terms.find_root(to)).is_some()
                        && let Shape::Projection(_, subject, ..) = typed.types.get(left)
                        && let Shape::Parameter(subject, _) = typed.types.get(subject)
                        && let Some(Argument::Type(arg)) =
                            self.checker.generics.argument(owner, args, subject)
                        && terms.find_root(arg).concrete().is_some() =>
                {
                    equalities.push((left, to));
                }
                _ => {}
            }
        }
        if bounds.is_empty() && equalities.is_empty() {
            return Ok(());
        }
        let arguments = args.to_vec();
        let lifetimes = typed.types.region_lists.get(regions).to_vec();
        for bound in bounds {
            let goal = self.scratch.trait_work.proof.instantiate(
                (self.checker, site, &mut self.scratch.terms),
                bound,
                Some(owner),
                &lifetimes,
                &arguments,
            )?;
            self.prove_body_trait(site, &goal)?;
        }
        for (left, to) in equalities {
            let generics = &self.checker.generics;
            let mut subst = Substitute::new(
                &mut self.checker.typed.types,
                &mut self.scratch.terms,
                self.checker.graph,
                site,
                |param| generics.argument(owner, &arguments, param),
            );
            let projection = subst.apply(left)?;
            if let Some(ty) = projection.concrete() {
                let actual = self.normalize_required_type(site, ty)?;
                self.unify(to, actual.into(), site)?;
            }
        }
        Ok(())
    }
}
