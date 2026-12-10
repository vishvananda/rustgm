//! Iterative ownership-aware type recipes finish children before their parents.
use super::{Context, Declarations, DefId, Key, Kind, Stage, TypeId, g, s, signatures};

#[derive(Clone, Copy)]
enum Task {
    Enter(Key, Context),
    Reference(Key, Context),
    Nominal(Key, Context),
    Function(Key, Context, signatures::Parts),
    Tuple(Key, Context, crate::types::ListId),
    Dynamic(Key, Context, Context),
    Closure(Key, Context),
}

impl Stage {
    pub(crate) fn ty(
        &mut self,
        facts: &Declarations,
        ty: TypeId,
        context: Context,
    ) -> Result<g::TypeRef, &'static str> {
        self.graph.roots = self.graph.roots.saturating_add(1);
        let root = self.type_key(facts, ty, context)?;
        if let Some(&completed) = self.graph.types.get(&root) {
            self.graph.hits = self.graph.hits.saturating_add(1);
            return Ok(completed);
        }
        let mut pending = Vec::new();
        self.type_work(&mut pending, Task::Enter(root, context))?;
        while let Some(task) = pending.pop() {
            self.charge(1)?;
            let (key, context) = match task {
                Task::Enter(key, context)
                | Task::Reference(key, context)
                | Task::Nominal(key, context)
                | Task::Function(key, context, _)
                | Task::Tuple(key, context, _)
                | Task::Dynamic(key, context, _)
                | Task::Closure(key, context) => (key, context),
            };
            if self.graph.types.contains_key(&key) {
                self.graph.hits = self.graph.hits.saturating_add(1);
                continue;
            }
            let kind = facts
                .types
                .kind(key.ty)
                .ok_or("source type graph has an unknown child")?;
            let row = match task {
                Task::Enter(_, _) => match self.enter(facts, key, kind, context, &mut pending)? {
                    Some(row) => row,
                    None => continue,
                },
                Task::Reference(_, _) | Task::Nominal(_, _) => {
                    self.type_row(facts, key, kind, context)?
                }
                Task::Function(_, _, parts) => s::Type::Function(self.signature_roots(
                    facts,
                    parts,
                    context,
                    signatures::Roots::Completed,
                )?),
                Task::Tuple(_, _, elements) => self.tuple_row(facts, elements, context)?,
                Task::Dynamic(_, _, inner) => self.dynamic_recipe(facts, kind, context, inner)?,
                Task::Closure(_, _) => self.closure_type_row(facts, kind, context)?,
            };
            self.budget.grow_vec(&mut self.rows.types, 1)?;
            self.budget.grow_map(&mut self.graph.types, 1)?;
            let id = g::TypeRef(
                u32::try_from(self.rows.types.len()).map_err(|_| "source type table overflow")?,
            );
            self.rows.types.push(row);
            self.graph.types.insert(key, id);
            if key.context.is_some() {
                self.graph.contextual_nodes = self.graph.contextual_nodes.saturating_add(1);
            }
        }
        self.graph
            .types
            .get(&root)
            .copied()
            .ok_or("source type root did not complete")
    }

    /// Enter one type: push the children a composite row needs and report
    /// `None`, or complete a leaf row at once.
    fn enter(
        &mut self,
        facts: &Declarations,
        key: Key,
        kind: Kind,
        context: Context,
        pending: &mut Vec<Task>,
    ) -> Result<Option<s::Type>, &'static str> {
        match kind {
            Kind::Reference {
                referent: child, ..
            }
            | Kind::Pointer { pointee: child, .. }
            | Kind::Slice(child)
            | Kind::Array { element: child, .. }
            | Kind::ArrayTerm { element: child, .. }
            | Kind::Pattern { base: child, .. }
                if matches!(kind, Kind::Reference { .. }) || self.body_nodes() =>
            {
                // A pointer, slice, array or pattern row, like a
                // reference, follows its one completed child.
                self.type_work(pending, Task::Reference(key, context))?;
                let child = self.type_key(facts, child, context)?;
                self.type_work(pending, Task::Enter(child, context))?;
                Ok(None)
            }
            Kind::Adt(_, arguments) if self.nominal_transport() => {
                self.type_work(pending, Task::Nominal(key, context))?;
                let arguments = facts
                    .types
                    .arguments(arguments)
                    .ok_or("source nominal argument list is unknown")?;
                for argument in arguments {
                    if let crate::types::arguments::Argument::Type(ty) = argument {
                        let child = self.type_key(facts, ty, context)?;
                        self.type_work(pending, Task::Enter(child, context))?;
                    }
                }
                Ok(None)
            }
            Kind::Dynamic {
                arguments,
                bound_regions,
                ..
            } if self.declaration_policies() => {
                self.enter_dynamic(facts, key, context, arguments, bound_regions, pending)?;
                Ok(None)
            }
            Kind::Closure {
                arguments,
                signature,
                environment,
                ..
            } if self.declaration_policies() => {
                self.enter_closure(
                    facts,
                    key,
                    context,
                    arguments,
                    signature,
                    environment,
                    pending,
                )?;
                Ok(None)
            }
            Kind::Function { .. } => {
                self.enter_function(facts, key, context, pending)?;
                Ok(None)
            }
            Kind::Tuple(elements) if key.ty != TypeId::UNIT && self.body_nodes() => {
                self.type_work(pending, Task::Tuple(key, context, elements))?;
                let elements = facts
                    .types
                    .list(elements)
                    .ok_or("source tuple element list is unknown")?;
                for &element in elements.iter().rev() {
                    let child = self.type_key(facts, element, context)?;
                    self.type_work(pending, Task::Enter(child, context))?;
                }
                Ok(None)
            }
            _ => self.type_row(facts, key, kind, context).map(Some),
        }
    }

    /// Completed element recipes become one contiguous run of `roots`.
    fn tuple_row(
        &mut self,
        facts: &Declarations,
        elements: crate::types::ListId,
        context: Context,
    ) -> Result<s::Type, &'static str> {
        let elements = facts
            .types
            .list(elements)
            .ok_or("source tuple element list is unknown")?;
        self.reserve(elements.len().saturating_mul(4 * size_of::<g::TypeRef>()))?;
        let start =
            u32::try_from(self.rows.roots.len()).map_err(|_| "source tuple roots overflow")?;
        for &element in elements {
            self.charge(1)?;
            let child = self.type_key(facts, element, context)?;
            let completed = self
                .graph
                .types
                .get(&child)
                .copied()
                .ok_or("source tuple element was not completed before its tuple")?;
            self.rows.roots.push(completed);
        }
        let end =
            u32::try_from(self.rows.roots.len()).map_err(|_| "source tuple roots overflow")?;
        Ok(s::Type::Tuple(g::Range { start, end }))
    }

    fn type_work(&mut self, pending: &mut Vec<Task>, value: Task) -> Result<(), &'static str> {
        self.charge(1)?;
        if pending.len() == pending.capacity() {
            self.scratch(
                pending
                    .len()
                    .saturating_add(1)
                    .saturating_mul(4)
                    .saturating_mul(size_of::<Task>()),
            )?;
        }
        pending.push(value);
        Ok(())
    }

    fn enter_dynamic(
        &mut self,
        facts: &Declarations,
        key: Key,
        context: Context,
        arguments: crate::types::GenericArgs,
        bound_regions: u32,
        pending: &mut Vec<Task>,
    ) -> Result<(), &'static str> {
        let binder = Context {
            body: context.body,
            ..self.frame(
                context.owner,
                context.frame,
                s::BinderKind::DynamicType,
                bound_regions,
            )?
        };
        self.type_work(pending, Task::Dynamic(key, context, binder))?;
        let arguments = facts
            .types
            .arguments(arguments)
            .ok_or("source trait object lost its actual arguments")?;
        for argument in arguments {
            if let crate::types::arguments::Argument::Type(ty) = argument {
                let child = self.type_key(facts, ty, binder)?;
                self.type_work(pending, Task::Enter(child, binder))?;
            }
        }
        Ok(())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "closure recipe entry receives its canonical closure fields alongside the traversal stack"
    )]
    fn enter_closure(
        &mut self,
        facts: &Declarations,
        key: Key,
        context: Context,
        arguments: crate::types::GenericArgs,
        signature: TypeId,
        environment: TypeId,
        pending: &mut Vec<Task>,
    ) -> Result<(), &'static str> {
        self.type_work(pending, Task::Closure(key, context))?;
        let env = self.type_key(facts, environment, context)?;
        self.type_work(pending, Task::Enter(env, context))?;
        let sig = self.type_key(facts, signature, context)?;
        self.type_work(pending, Task::Enter(sig, context))?;
        let arguments = facts
            .types
            .arguments(arguments)
            .ok_or("source closure lost its actual arguments")?;
        for argument in arguments {
            if let crate::types::arguments::Argument::Type(ty) = argument {
                let child = self.type_key(facts, ty, context)?;
                self.type_work(pending, Task::Enter(child, context))?;
            }
        }
        Ok(())
    }

    fn closure_type_row(
        &mut self,
        facts: &Declarations,
        kind: Kind,
        context: Context,
    ) -> Result<s::Type, &'static str> {
        let Kind::Closure {
            identity,
            arguments,
            signature,
            environment,
        } = kind
        else {
            return Err("source closure recipe changed its canonical kind");
        };
        let closure = self.closure_ref(identity)?;
        let arguments = self.arguments(facts, arguments, context)?;
        let signature = self.completed_child(facts, signature, context)?;
        let environment = self.completed_child(facts, environment, context)?;
        self.reserve(4 * size_of::<s::ClosureType>())?;
        let table = self
            .cold()?
            .closures
            .get_or_insert_with(|| Box::new(s::ClosureColumns::default()));
        let reference = s::ClosureTypeRef(
            u32::try_from(table.types.len()).map_err(|_| "source closure type table overflow")?,
        );
        table.types.push(s::ClosureType {
            closure,
            arguments,
            signature,
            environment,
        });
        Ok(s::Type::Closure(reference))
    }

    fn enter_function(
        &mut self,
        facts: &Declarations,
        key: Key,
        parent: Context,
        pending: &mut Vec<Task>,
    ) -> Result<(), &'static str> {
        let parts = signatures::Parts::actual(facts, key.ty)?;
        let contextual = facts
            .types
            .needs_region_context(key.ty)
            .ok_or("source anonymous callable has no actual region summary")?;
        if ((parts.bound_regions != 0 || contextual) && !self.declaration_policies())
            || !parts.anonymous_source(self.declaration_policies(), self.checked_calls())
        {
            return Err("source anonymous callable requires its supported closed Rust frame");
        }
        self.bind_type_arena(facts)?;
        let context = Context {
            body: contextual.then_some(parent.body).flatten(),
            ..self.frame(
                parent.owner,
                contextual.then_some(parent.frame).flatten(),
                s::BinderKind::CallableType,
                parts.bound_regions,
            )?
        };
        self.type_work(pending, Task::Function(key, context, parts))?;
        let result = self.type_key(facts, parts.result, context)?;
        self.type_work(pending, Task::Enter(result, context))?;
        let parameters = facts
            .types
            .list(parts.parameters)
            .ok_or("source callable input list is unknown")?;
        for &parameter in parameters.iter().rev() {
            let child = self.type_key(facts, parameter, context)?;
            self.type_work(pending, Task::Enter(child, context))?;
        }
        Ok(())
    }

    fn type_row(
        &mut self,
        facts: &Declarations,
        key: Key,
        kind: Kind,
        context: Context,
    ) -> Result<s::Type, &'static str> {
        Ok(match kind {
            Kind::Projection(application) if self.compiler_operations() || self.body_nodes() => {
                self.projection_recipe(facts, application, context)?
            }
            Kind::Opaque(id, captures) if self.compiler_operations() => {
                self.opaque_type(facts, id, captures, context)?
            }
            Kind::Adt(item, arguments) if self.nominal_transport() => s::Type::Nominal {
                declaration: self.address(crate::resolve::model::DefId(item.0))?,
                arguments: self.arguments(facts, arguments, context)?,
            },
            Kind::Foreign(item) if self.declaration_policies() => {
                s::Type::Foreign(self.declaration(DefId(item.0))?)
            }
            Kind::Parameter(parameter) => s::Type::Parameter(
                *self
                    .graph
                    .parameters
                    .get(&parameter)
                    .ok_or("source type uses an unreserved actual parameter slot")?,
            ),
            Kind::Reference {
                mutable,
                region,
                referent,
            } => s::Type::Reference {
                mutable,
                region: self.region(region, context)?,
                referent: self.completed_child(facts, referent, context)?,
            },
            Kind::FunctionItem {
                item, arguments, ..
            } => s::Type::FunctionItem(self.function_application(facts, item, arguments, context)?),
            Kind::Pointer { mutable, pointee } if self.body_nodes() => s::Type::RawPointer {
                mutable,
                pointee: self.completed_child(facts, pointee, context)?,
            },
            Kind::Slice(element) if self.body_nodes() => {
                s::Type::Slice(self.completed_child(facts, element, context)?)
            }
            Kind::Pattern { base, constraint } if self.body_nodes() => {
                self.pattern_row(facts, base, constraint, context)?
            }
            Kind::Array { element, length } if self.body_nodes() => {
                let element = self.completed_child(facts, element, context)?;
                let usize = TypeId::primitive(crate::types::Primitive::Usize);
                let ty = self.ty(facts, usize, context)?;
                let bits = u128::from(length);
                self.array_row(element, s::ConstTerm::Value(s::ConstValue { ty, bits }))?
            }
            Kind::ArrayTerm { element, length } if self.body_nodes() => {
                let element = self.completed_child(facts, element, context)?;
                let term = self.const_term(facts, length, context)?;
                self.array_row(element, term)?
            }
            Kind::Primitive(crate::types::Primitive::Str) if self.body_nodes() => s::Type::Str,
            Kind::Never if self.body_nodes() => s::Type::Never,
            Kind::Primitive(crate::types::Primitive::F16) if self.declaration_policies() => {
                s::Type::F16
            }
            Kind::Primitive(crate::types::Primitive::F128) if self.declaration_policies() => {
                s::Type::F128
            }
            Kind::Primitive(_) | Kind::Tuple(_)
                if key.ty == TypeId::UNIT || matches!(kind, Kind::Primitive(_)) =>
            {
                s::Type::Scalar(
                    crate::sema::crates::export_scalar(facts, key.ty)
                        .map_err(|_| "source scalar type is outside the supported profile")?,
                )
            }
            _ => return Err("source type form requires an explicitly supported transport row"),
        })
    }

    /// Version thirteen: a pattern row over its completed base. A range's
    /// canonical endpoints are appended in type-row order. Version fourteen
    /// also carries a non-null pattern over a type parameter, as in core's
    /// `DispatchFromDyn` impl header.
    fn pattern_row(
        &mut self,
        facts: &Declarations,
        base: TypeId,
        constraint: crate::types::Constraint,
        context: Context,
    ) -> Result<s::Type, &'static str> {
        let constraint = match constraint {
            crate::types::Constraint::NonNull => {
                match facts.types.kind(base) {
                    Some(Kind::Pointer { .. }) => {}
                    Some(Kind::Parameter(_)) if self.declaration_policies() => {}
                    Some(Kind::Parameter(_)) => {
                        return Err(
                            "source non-null pattern over a type parameter is not transported",
                        );
                    }
                    _ => return Err("source non-null pattern requires a raw pointer base"),
                }
                s::PatternConstraint::NonNull
            }
            crate::types::Constraint::ScalarRange(id) => {
                let range = facts
                    .types
                    .scalar_range(id)
                    .filter(|range| range.base == base)
                    .ok_or("source scalar pattern lost its canonical interval")?;
                self.reserve(4 * size_of::<s::PatternRange>())?;
                let ranges = &mut self.cold()?.pattern_ranges;
                let reference = s::PatternRangeRef(
                    u32::try_from(ranges.len()).map_err(|_| "source pattern range overflow")?,
                );
                ranges.push(s::PatternRange {
                    start: range.start,
                    end: range.end,
                });
                s::PatternConstraint::Range(reference)
            }
        };
        Ok(s::Type::Pattern {
            base: self.completed_child(facts, base, context)?,
            constraint,
        })
    }

    /// Version thirteen: an array row over its completed element. Its length
    /// term is appended in type-row order, after any row the term's own type
    /// needed, so the row that follows is the one that names it.
    fn array_row(
        &mut self,
        element: g::TypeRef,
        length: s::ConstTerm,
    ) -> Result<s::Type, &'static str> {
        self.reserve(4 * size_of::<s::ConstTerm>())?;
        let lengths = &mut self.cold()?.array_lengths;
        let reference = s::ArrayLengthRef(
            u32::try_from(lengths.len()).map_err(|_| "source array length overflow")?,
        );
        lengths.push(length);
        Ok(s::Type::Array {
            element,
            length: reference,
        })
    }

    /// The single child of a reference, pointer, slice or array row, which
    /// the iterative walk completed before its parent.
    fn completed_child(
        &mut self,
        facts: &Declarations,
        child: TypeId,
        context: Context,
    ) -> Result<g::TypeRef, &'static str> {
        let child = self.type_key(facts, child, context)?;
        self.graph
            .types
            .get(&child)
            .copied()
            .ok_or("source referent was not completed before its parent")
    }
}
