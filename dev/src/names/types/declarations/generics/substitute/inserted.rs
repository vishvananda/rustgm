use super::{Argument, HashMap, List, Region, Result, Shape, Term, Walk, regions};

struct Insertion {
    amount: u32,
    mapped: HashMap<(Term, u32), Term>,
}

impl Insertion {
    fn region(amount: u32, region: Region, nesting: u32) -> Region {
        match region {
            Region::Bound { depth, .. } if depth >= nesting => {
                regions::substitute::shift(region, amount)
            }
            _ => region,
        }
    }
}

impl Walk<'_> {
    pub(super) fn shift_inserted(&mut self, term: Term, amount: u32) -> Result<Term> {
        // A partially inferred argument may already contain caller lifetimes.
        // Shift its known parts under the callee's binder in every crate.
        if amount == 0 {
            return Ok(term);
        }
        let root = self.terms.find_root(term);
        self.shifted.reset();
        let shifted = if let Some(ty) = root.concrete() {
            self.shifted
                .rewrite(self.types, ty, 0, &|region, nesting| {
                    Insertion::region(amount, region, nesting)
                })
                .into()
        } else {
            self.shift_open_insert(
                root,
                (0, 0),
                &mut Insertion {
                    amount,
                    mapped: HashMap::default(),
                },
            )?
        };
        // Source graphs match trait obligations on the resolved argument.
        // The bootstrap views keep an unchanged inference variable so the
        // enclosing nominal type is interned in declaration order.
        Ok(if shifted == root && !self.graph.has_source_sysroot() {
            term
        } else {
            shifted
        })
    }

    fn shift_open_insert(
        &mut self,
        term: Term,
        (nesting, height): (u32, u32),
        insert: &mut Insertion,
    ) -> Result<Term> {
        let root = self.terms.find_root(term);
        let amount = insert.amount;
        let region = |region| Insertion::region(amount, region, nesting);
        if let Some(ty) = root.concrete() {
            return Ok(self
                .shifted
                .rewrite(self.types, ty, nesting, &|region, inner| {
                    Insertion::region(amount, region, inner)
                })
                .into());
        }
        if let Some(&mapped) = insert.mapped.get(&(root, nesting)) {
            return Ok(mapped);
        }
        let Some(original) = self.terms.shape(self.types, root) else {
            // The caller still owns this type hole. Keep it live in both
            // signatures while lifting regions in its known neighbors.
            return Ok(root);
        };
        if height == 128 || insert.mapped.len() == self.budget {
            return Err(self.budget_error());
        }
        let next = (nesting, height + 1);
        let mut children = Vec::new();
        let mut changed = false;
        let shape = match original {
            Shape::Closure(id, signature, arguments, environment) => {
                // An open result can keep the closure deferred even though
                // its captures already borrow the caller's parameters.
                let storage = self.shift_open_insert(environment, next, insert)?;
                let callable = self.shift_open_insert(signature, next, insert)?;
                let (arguments, changed) = self.shift_insert_arguments(arguments, next, insert)?;
                let mapped = if changed || storage != environment || callable != signature {
                    self.terms.closure(id, callable, &arguments, storage)
                } else {
                    root
                };
                insert.mapped.insert((root, nesting), mapped);
                return Ok(mapped);
            }
            Shape::Aggregate(def, index, lifetimes, arguments) => {
                let (lifetimes, l) = self.shift_insert_regions(lifetimes, region);
                let (arguments, a) = self.shift_insert_arguments(arguments, next, insert)?;
                let mapped = if l || a {
                    self.terms
                        .nominal(self.types, def, index, lifetimes, &arguments)
                } else {
                    root
                };
                insert.mapped.insert((root, nesting), mapped);
                return Ok(mapped);
            }
            Shape::Opaque(def, flags, lifetimes, arguments) => {
                let (lifetimes, l) = self.shift_insert_regions(lifetimes, region);
                let (arguments, a) = self.shift_insert_arguments(arguments, next, insert)?;
                let mapped = if l || a {
                    self.terms
                        .opaque(self.types, def, flags, lifetimes, &arguments)
                } else {
                    root
                };
                insert.mapped.insert((root, nesting), mapped);
                return Ok(mapped);
            }
            Shape::Tuple(fields)
            | Shape::Function {
                parameters: fields, ..
            } => {
                let scope = (
                    nesting + u32::from(matches!(original, Shape::Function { .. })),
                    height + 1,
                );
                for index in 0..self.terms.list_len(self.types, root, fields) {
                    let child = self.terms.list_child(self.types, root, fields, index);
                    let mapped = self.shift_open_insert(child, scope, insert)?;
                    changed |= mapped != child;
                    children.push(mapped);
                }
                match original {
                    Shape::Tuple(_) => original,
                    Shape::Function {
                        binders,
                        parameters,
                        result,
                        unsafe_,
                        abi,
                        variadic,
                    } => Shape::Function {
                        binders,
                        parameters,
                        unsafe_,
                        abi,
                        variadic,
                        result: self.shift_open_insert(result, scope, insert)?,
                    },
                    _ => unreachable!(),
                }
            }
            Shape::Reference(mutable, lifetime, child) => Shape::Reference(
                mutable,
                region(lifetime),
                self.shift_open_insert(child, next, insert)?,
            ),
            Shape::Array(child, length) => {
                Shape::Array(self.shift_open_insert(child, next, insert)?, length)
            }
            Shape::DependentArray(child, length) => {
                Shape::DependentArray(self.shift_open_insert(child, next, insert)?, length)
            }
            Shape::Pattern(child, domain) => {
                Shape::Pattern(self.shift_open_insert(child, next, insert)?, domain)
            }
            Shape::Slice(child) => Shape::Slice(self.shift_open_insert(child, next, insert)?),
            Shape::Pointer(mutable, child) => {
                Shape::Pointer(mutable, self.shift_open_insert(child, next, insert)?)
            }
            _ => return Ok(root),
        };
        let mapped = if changed || shape != original {
            self.terms.structure(self.types, shape, &children)
        } else {
            root
        };
        insert.mapped.insert((root, nesting), mapped);
        Ok(mapped)
    }

    fn shift_insert_regions(
        &mut self,
        lifetimes: List,
        shift: impl Fn(Region) -> Region,
    ) -> (List, bool) {
        let originals = self.types.region_lists.get(lifetimes);
        if !originals.iter().any(|&region| shift(region) != region) {
            return (lifetimes, false);
        }
        let shifted: Vec<_> = originals.iter().copied().map(shift).collect();
        (self.types.region_lists.intern(&shifted), true)
    }

    fn shift_insert_arguments(
        &mut self,
        arguments: List,
        scope: (u32, u32),
        insert: &mut Insertion,
    ) -> Result<(Vec<Argument>, bool)> {
        let mut args = self.terms.deferred_arguments(arguments).to_vec();
        let mut changed = false;
        for arg in &mut args {
            if let Argument::Type(ty) = arg {
                let mapped = self.shift_open_insert(*ty, scope, insert)?;
                changed |= *ty != mapped;
                *ty = mapped;
            }
        }
        Ok((args, changed))
    }
}
