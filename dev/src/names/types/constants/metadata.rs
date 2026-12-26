use super::super::caller::CallSite;
use super::control::ConstantFrame;
use super::{
    AggregateOp, BinaryOp, Cast, Checker, ConstantPlace, ConstantPointer, DefId, Error, Evaluation,
    ExpansionError, FileId, Graph, HashMap, LocationRoot, Missing, PointerAddress, Primitive,
    Range, Result, Shape, Site, StorageProjection, TypeId, TypedCrate, TypedValue, Types, UnaryOp,
    Value, cast, extend, instances, mask, products, query, store,
};
use crate::names::metadata::InlineId;
use crate::names::types::declarations::generics::Argument;
use crate::names::types::metadata::InlinePayload;

mod storage;

impl Evaluation<'_, '_> {
    pub(in crate::names::types) fn execute_imported_const(
        &mut self,
        source: Site,
        origin: CallSite,
        item: TypeId,
        arguments: &[Value],
        steps: &mut usize,
    ) -> Result<Value> {
        let item = self.checker.typed.types.callable_leaf(item);
        self.validate_const_callable_bounds(source, item, None)?;
        let mut item = self.select_const_trait_item(source, item)?;
        if let query::Access::Query(checker) | query::Access::Complete(checker) = &mut self.checker
        {
            // Substitution can leave associated results in the callee's
            // arguments. Evaluate the same application as native instances.
            item = checker.normalize_projected_storage(source, item)?;
        }
        if let Some(ty) = self.const_drop_target(source, item)? {
            self.const_drop_reference(source, arguments[0], ty)?;
            return Ok(self.metadata_product(None, std::iter::empty()));
        }
        if self.is_const_trivial_clone(item) {
            let [receiver] = arguments else {
                return Err(self.checker.error(source, "invalid pattern clone receiver"));
            };
            return self.const_trivial_clone(source, *receiver);
        }
        if let Some(tuple) = self.const_tuple_clone_result(item) {
            let [receiver] = arguments else {
                return Err(self.checker.error(source, "invalid tuple clone receiver"));
            };
            return self.execute_portable_tuple_clone(source, tuple, *receiver, steps);
        }
        if let Shape::Item(def, ..) = self.checker.typed.types.get(item)
            && let Some(target) = self.const_panic_redirect(source, def)?
        {
            item = target;
        }
        let typed = &self.checker.typed;
        let def = match typed.types.get(item) {
            Shape::Item(def, ..) if self.const_panic_hook(def) => {
                self.validate_const_panic_payload(source, def, item)?;
                return Err(self.const_panic(source));
            }
            Shape::Item(def, ..) if let Some(operation) = self.checker.graph.memory_op(def) => {
                if operation.runtime_only() {
                    return Err(self.checker.error(
                        source,
                        "runtime-only intrinsic is not allowed during constant evaluation",
                    ));
                }
                let tasks = self.tasks.len();
                let values = self.values.len();
                self.values.extend_from_slice(arguments);
                let result = self
                    .const_memory(operation, item, source)
                    .and_then(|()| self.evaluate_tasks_above(source, false, tasks));
                self.tasks.truncate(tasks);
                self.values.truncate(values);
                return result;
            }
            Shape::Item(def, ..)
                if let Some(operation) = self
                    .checker
                    .graph
                    .source_intrinsic(def)
                    .filter(|op| op.eval_intrinsic()) =>
            {
                let mark = self.values.len();
                self.values.extend_from_slice(arguments);
                let result = self
                    .const_source_intrinsic(item, source, operation, origin)
                    .and_then(|()| super::pop_value(&mut self.values).map_err(Into::into));
                self.values.truncate(mark);
                return result;
            }
            Shape::Item(def, ..)
                if let Some(&(_, variant)) = typed.aggregates.constructors.get(&def) =>
            {
                if typed.aggregates.variants[variant as usize].fields.len() != arguments.len() {
                    return Err(self
                        .checker
                        .error(source, "invalid metadata constructor arguments"));
                }
                return Ok(self.metadata_product(Some(variant), arguments.iter().copied()));
            }
            Shape::Item(def, ..) if let Some(variant) = self.library_record_variant(def) => {
                if arguments.len() != 1 {
                    return Err(self
                        .checker
                        .error(source, "invalid metadata record constructor arguments"));
                }
                return Ok(self.metadata_product(Some(variant), arguments.iter().copied()));
            }
            Shape::Item(def, ..) if self.checker.graph.atomic_op(def).is_some() => {
                return Err(self.checker.error(
                    source,
                    "runtime-only intrinsic is not allowed during constant evaluation",
                ));
            }
            Shape::Item(def, ..) if typed.imported_const_functions.contains(&def) => def,
            // A library body can reach a local const implementation through a
            // `[const]` bound, as `FromResidual` calls the caller's `From`.
            // That callee runs from its checked local body.
            Shape::Item(def, ..) if self.checker.const_facts.functions.contains_key(&def) => {
                let floor = self.tasks.len();
                let values = self.values.len();
                self.values.extend_from_slice(arguments);
                let result = self
                    .enter_const_function(source, def, item, None)
                    .and_then(|()| self.evaluate_tasks_above(source, false, floor));
                self.tasks.truncate(floor);
                self.values.truncate(values);
                return result;
            }
            Shape::Item(..) => {
                return Err(self
                    .checker
                    .error(source, "cannot evaluate a non-const metadata function"));
            }
            Shape::Closure(id, ..) if typed.imported_const_functions.contains(&id.symbol()) => {
                id.symbol()
            }
            Shape::Closure(id, _, _, store::UNIT) if typed.templates.contains_key(&id.symbol()) => {
                id.symbol()
            }
            _ => {
                return Err(self.checker.error(
                    source,
                    "metadata constant callee has no executable const body",
                ));
            }
        };
        if !self.checker.typed.imported_bodies.contains_key(&def)
            && let query::Access::Query(checker) | query::Access::Complete(checker) =
                &mut self.checker
        {
            checker.demand_imported_body(def, source)?;
        }
        let Some(body) = self.checker.typed.imported_bodies.get(&def).cloned() else {
            return Err(self.checker.error(
                source,
                "constant evaluation requires a loaded metadata body",
            ));
        };
        let caller = self.tracked_call_origin(def, origin);
        let control = self.control.get_or_insert_with(Box::default);
        if control.calls.len() >= 128 {
            return Err(self
                .checker
                .error(source, "constant execution frame limit exceeded"));
        }
        control.calls.push((source, ConstantFrame::Callable(item)));
        self.retain_caller(caller)?;
        let result = body.execute_constant(self, source, arguments, steps);
        self.control
            .as_mut()
            .ok_or(Missing("constant evaluation control state"))?
            .pop_call();
        result
    }

    pub(in crate::names::types) fn metadata_error(
        &self,
        source: Site,
        message: &'static str,
    ) -> ExpansionError {
        self.checker.error(source, message)
    }

    pub(in crate::names::types) fn execute_imported_inline(
        &mut self,
        source: Site,
        id: InlineId,
        steps: &mut usize,
    ) -> Result<TypedValue> {
        self.execute_inline_payload(source, id, steps, false)
            .map(|(value, _)| value)
    }

    fn execute_inline_payload(
        &mut self,
        source: Site,
        id: InlineId,
        steps: &mut usize,
        native: bool,
    ) -> Result<(TypedValue, bool)> {
        let item = self
            .control
            .as_ref()
            .and_then(|control| control.calls.last())
            .map(|&(_, item)| item)
            .ok_or_else(|| {
                self.checker.error(
                    source,
                    "metadata inline constant requires an enclosing application",
                )
            })?;
        let key = (item, id);
        if let Some(&value) = self
            .control
            .as_ref()
            .ok_or(Missing("constant evaluation control state"))?
            .imported_inline
            .get(&key)
        {
            return Ok((value, false));
        }
        if let query::Access::Query(checker) | query::Access::Complete(checker) = &mut self.checker
        {
            checker.demand_imported_inline(id, source)?;
        }
        let inline = self
            .checker
            .typed
            .imported_inline
            .as_ref()
            .and_then(|bodies| bodies.get(&id))
            .cloned()
            .ok_or_else(|| {
                self.checker.error(
                    source,
                    "constant evaluation requires a loaded metadata const block",
                )
            })?;
        if item
            .parts(&self.checker.typed.types)
            .is_none_or(|(owner, ..)| owner != inline.owner)
        {
            return Err(self.checker.error(
                source,
                "metadata const block is outside its enclosing application",
            ));
        }
        let mut ty = self.metadata_type(source, inline.ty)?;
        if let query::Access::Query(checker) | query::Access::Complete(checker) = &mut self.checker
        {
            // Use the same closed storage type as the specialized body that
            // consumes this value, including projections inside aggregates.
            ty = checker.normalize_projected_storage(source, ty)?;
        }
        if let Some(repeat) = inline.repeat {
            let repeat = self.metadata_type(source, repeat)?;
            if matches!(self.metadata_types().get(repeat), Shape::Array(_, [0, 0])) {
                return Ok((
                    TypedValue {
                        ty,
                        value: Value::Unfilled,
                    },
                    true,
                ));
            }
        }
        let control = self
            .control
            .as_mut()
            .ok_or(Missing("constant evaluation control state"))?;
        if control.calls.len() >= 128 {
            return Err(self
                .checker
                .error(source, "constant execution frame limit exceeded"));
        }
        control.calls.push((source, item));
        let result = self.evaluate_inline_value(source, &inline, ty, steps, native);
        self.control
            .as_mut()
            .ok_or(Missing("constant evaluation control state"))?
            .calls
            .pop();
        let value = result?;
        self.validate_retained_storage(source, ty, value)?;
        let typed = TypedValue { ty, value };
        let values = &mut self
            .control
            .as_mut()
            .ok_or(Missing("constant evaluation control state"))?
            .imported_inline;
        if values.len() < 65_536 {
            values.insert(key, typed);
        }
        Ok((typed, false))
    }

    fn evaluate_inline_value(
        &mut self,
        source: Site,
        inline: &super::super::metadata::ImportedInline,
        ty: TypeId,
        steps: &mut usize,
        native: bool,
    ) -> Result<Value> {
        let native_promotion = inline.promotion && native;
        if native_promotion && matches!(self.checker.typed.types.get(ty), Shape::Array(_, [0, 0])) {
            return Ok(Value::Unfilled);
        }
        let retaining = self.retaining_promotion;
        self.retaining_promotion |= inline.promotion;
        let previous_fault = std::mem::take(&mut self.outcome.runtime_fault);
        let result = match &inline.payload {
            InlinePayload::Body(body) => body.execute_constant(self, source, &[], steps),
            InlinePayload::Value(graph) => {
                if let query::Access::Query(checker) | query::Access::Complete(checker) =
                    &mut self.checker
                {
                    let types: Vec<_> = graph.storage_types().collect();
                    checker.prepare_value_graph_types(&types)?;
                }
                graph
                    .materialize(&self.checker.typed, self.products.storage(false))
                    .map_err(|message| self.checker.error(source, message))
            }
            InlinePayload::EmptyPromotion => {
                Ok(self.products.storage(false).pack(None, std::iter::empty()))
            }
        };
        let fault = std::mem::replace(&mut self.outcome.runtime_fault, previous_fault);
        self.retaining_promotion = retaining;
        if native_promotion && fault && result.is_err() {
            return Ok(Value::Unfilled);
        }
        self.outcome.runtime_fault |= fault;
        result
    }

    pub(in crate::names::types) fn metadata_promoted_place(
        &mut self,
        source: Site,
        id: InlineId,
        steps: &mut usize,
    ) -> Result<ConstantPlace> {
        let control = self
            .control
            .as_ref()
            .ok_or(Missing("constant evaluation control state"))?;
        let key = (
            control
                .calls
                .last()
                .ok_or(Missing("active constant call"))?
                .1,
            id,
        );
        let referent = if let Some(&referent) = control
            .imported_promotions
            .as_ref()
            .and_then(|refs| refs.get(&key))
        {
            referent
        } else {
            let backing = self.execute_imported_inline(source, id, steps)?;
            let mut place = ConstantPlace::owned(backing.value);
            place.ty = Some(backing.ty);
            place.writable = matches!(
                self.checker.typed.types.get(backing.ty),
                Shape::Array(_, [0, 0])
            );
            let Value::Reference(referent) = self.products.storage(false).reference(place) else {
                unreachable!()
            };
            self.control
                .as_mut()
                .ok_or(Missing("constant evaluation control state"))?
                .imported_promotions
                .get_or_insert_with(Box::default)
                .insert(key, referent);
            referent
        };
        self.dereference_place(source, Value::Reference(referent))
    }

    pub(in crate::names::types) fn metadata_type(
        &mut self,
        source: Site,
        ty: TypeId,
    ) -> Result<TypeId> {
        self.specialize_call_type(source, ty)
    }

    pub(in crate::names::types) fn metadata_types(&self) -> &Types {
        &self.checker.typed.types
    }

    pub(in crate::names::types) fn metadata_scalar(&self, id: u32) -> Value {
        Value::Scalar(self.checker.typed.imported_scalars[id as usize])
    }

    pub(in crate::names::types) fn metadata_image(
        &mut self,
        source: Site,
        ty: TypeId,
        id: u32,
    ) -> Result<Value> {
        let ty = self.metadata_type(source, ty)?;
        self.demand_image_value(id, ty, source)
    }

    pub(in crate::names::types) fn metadata_text(
        &mut self,
        source: Site,
        ty: TypeId,
        id: u32,
    ) -> Result<Value> {
        let Shape::Reference(false, _, pointee) = self.checker.typed.types.get(ty) else {
            return Err(self.checker.error(source, "invalid metadata text type"));
        };
        let bytes = self.checker.typed.patterns.text.get(id);
        let backing = self
            .checker
            .typed
            .byte_slice_backing(pointee, bytes.len())
            .and_then(|shape| self.checker.typed.types.find_shape(shape))
            .unwrap_or(pointee);
        Ok(self
            .products
            .storage(false)
            .text_literal(bytes, Some(backing)))
    }

    pub(in crate::names::types) fn metadata_owned_reference(
        &mut self,
        ty: TypeId,
        value: Value,
    ) -> Value {
        self.lifetimes.has_transient_borrows = true;
        self.products.storage(false).owned_reference(ty, value)
    }

    pub(in crate::names::types) fn metadata_constant(
        &mut self,
        source: Site,
        def: DefId,
    ) -> Result<Value> {
        if let Some(&value) = self.checker.typed.imported_constants.get(&def) {
            return Ok(self.imported_constant_value(value));
        }
        if let query::Access::Query(checker) | query::Access::Complete(checker) = &mut self.checker
        {
            let types = checker
                .typed
                .imported_value_graphs
                .get(&def)
                .map(|values| values.storage_types().collect::<Vec<_>>());
            if let Some(types) = types {
                checker.prepare_value_graph_types(&types)?;
            }
        }
        let typed = &self.checker.typed;
        let values = typed.imported_value_graphs.get(&def).ok_or_else(|| {
            self.checker
                .error(source, "metadata const body requires an evaluated constant")
        })?;
        materialize_graph(typed, &mut self.products, values, def)
            .map_err(|message| self.checker.error(source, message))
    }

    pub(in crate::names::types) fn metadata_static(
        &mut self,
        source: Site,
        def: DefId,
    ) -> Result<Value> {
        if !self.checker.typed.imported_statics.contains_key(&def) {
            return Err(self
                .checker
                .error(source, "metadata const body requires a static declaration"));
        }
        self.read_imported_static(def, source)
    }

    pub(in crate::names::types) fn metadata_parameter(
        &mut self,
        source: Site,
        parameter: DefId,
    ) -> Result<Value> {
        let item = self
            .control
            .as_ref()
            .ok_or(Missing("constant evaluation control state"))?
            .calls
            .last()
            .ok_or(Missing("active constant call"))?
            .1;
        let types = &self.checker.typed.types;
        let (def, arguments, _) = item
            .parts(types)
            .ok_or(Missing("constant application arguments"))?;
        let arguments = types.arguments.get(arguments);
        let templates = &self.checker.typed.templates;
        let argument = match item {
            ConstantFrame::Associated(use_) => self.selected_parameter(use_, parameter),
            ConstantFrame::Callable(_) => templates
                .get(&def)
                .and_then(|template| template.argument(templates, arguments, parameter))
                .or_else(|| self.checker.generics.argument(def, arguments, parameter))
                .and_then(|argument| match argument {
                    Argument::Const(value) => Some(value),
                    Argument::Type(_) => None,
                }),
        };
        argument
            .filter(|argument| argument.is_closed())
            .and_then(|argument| self.bound_const_argument(argument))
            .ok_or_else(|| {
                self.checker.error(
                    source,
                    "metadata const body requires a concrete const argument",
                )
            })
    }

    pub(in crate::names::types) fn metadata_unary(
        &self,
        source: Site,
        op: UnaryOp,
        ty: TypeId,
        literal: bool,
        value: u128,
    ) -> Result<Value> {
        self.scalar_unary(source, (op, ty, literal), value)
            .map(Value::scalar)
    }

    pub(in crate::names::types) fn metadata_binary(
        &mut self,
        source: Site,
        operator: (BinaryOp, TypeId, TypeId),
        operands: (u128, u128),
    ) -> Result<Value> {
        self.scalar_binary(source, operator, operands, false)
            .map(Value::scalar)
    }

    pub(in crate::names::types) fn metadata_cast(
        &self,
        from: TypeId,
        to: TypeId,
        value: u128,
    ) -> Value {
        Value::scalar(cast(self.primitive(from), self.primitive(to), value))
    }

    pub(in crate::names::types) fn metadata_enum_cast(
        &mut self,
        site: Site,
        to: TypeId,
        value: Value,
    ) -> Result<Value> {
        let variant = self.metadata_variant(value).ok_or_else(|| {
            self.checker
                .error(site, "constant cast requires an initialized enum")
        })?;
        let Primitive::Integer(to) = self.primitive(to) else {
            unreachable!()
        };
        let from = self.variant_kind(variant);
        let bits = self.constant_discriminant(variant, site)?;
        Ok(Value::scalar(extend(bits, from) & mask(to)))
    }

    pub(in crate::names::types) fn metadata_product(
        &mut self,
        variant: Option<u32>,
        fields: impl Iterator<Item = Value>,
    ) -> Value {
        self.products.storage(false).pack(variant, fields)
    }

    pub(in crate::names::types) fn metadata_variant_fields(
        &self,
        variant: u32,
    ) -> (std::ops::Range<u32>, bool) {
        let aggregates = &self.checker.typed.aggregates;
        let variant = &aggregates.variants[variant as usize];
        (
            variant.fields.clone(),
            aggregates.nominals[variant.owner as usize].is_union,
        )
    }

    pub(in crate::names::types) fn metadata_union(
        &mut self,
        variant: u32,
        field: u32,
        value: Value,
    ) -> Value {
        self.products.storage(false).union(variant, field, value)
    }

    pub(in crate::names::types) fn metadata_variant(&self, value: Value) -> Option<u32> {
        match value {
            Value::Product(id) => self.products.product(id).0,
            Value::Variant(variant) => Some(variant),
            _ => None,
        }
    }

    pub(in crate::names::types) fn metadata_repeat(&mut self, value: Value, count: u64) -> Value {
        self.products.storage(false).repeat(value, count)
    }

    pub(in crate::names::types) fn metadata_check_storage(
        &self,
        site: Site,
        more_slots: usize,
    ) -> Result<()> {
        let control = self
            .control
            .as_ref()
            .ok_or(Missing("constant evaluation control state"))?;
        let slot_bytes =
            std::mem::size_of::<Value>() + std::mem::size_of::<Option<std::num::NonZeroU32>>();
        let bytes = self.products.storage_bytes() + (control.slots.len() + more_slots) * slot_bytes;
        if bytes > self.products.storage_limit() {
            return Err(self
                .checker
                .error(site, "constant execution storage limit exceeded"));
        }
        Ok(())
    }

    pub(in crate::names::types) fn metadata_range_test(
        &self,
        ty: TypeId,
        range: u32,
        bits: u128,
    ) -> bool {
        use crate::names::types::patterns::ranks;
        let Shape::Primitive(primitive) = self.checker.typed.types.get(ty) else {
            return false;
        };
        let limits = self.checker.typed.patterns.ranges[range as usize];
        ranks::rank(primitive, bits).is_some_and(|rank| (limits.low..=limits.high).contains(&rank))
    }
}

pub(super) fn constant_application(
    types: &Types,
    item: TypeId,
) -> Option<(DefId, store::List, store::List)> {
    match types.get(item) {
        Shape::Item(def, _, arguments, lifetimes) => Some((def, arguments, lifetimes)),
        Shape::Closure(id, _, arguments, _) => Some((id.symbol(), arguments, store::List::EMPTY)),
        _ => None,
    }
}

impl Checker<'_> {
    /// Evaluates the imported inline constants of the instances from
    /// `first` and returns each new value with its source.
    pub(in crate::names::types) fn complete_imported_inline_constants(
        &mut self,
        instances: &instances::Instances,
        first: usize,
    ) -> Result<Vec<(Site, Value)>> {
        let mut values = Vec::new();
        if self.typed.imported_bodies.is_empty() {
            self.prepare_retained_constant_storage()?;
            return Ok(values);
        }
        let demanded = |typed: &TypedCrate, def| {
            typed
                .imported_bodies
                .get(&def)
                .filter(|body| !body.inline.is_empty())
                .cloned()
        };
        let Some(offset) = instances.bodies[first..]
            .iter()
            .position(|instance| demanded(&self.typed, instance.def).is_some())
        else {
            self.prepare_retained_constant_storage()?;
            return Ok(values);
        };
        let mut data = self.typed.data.take().unwrap_or_default();
        let mut evaluation = Evaluation::with_access(query::Access::Complete(self));
        std::mem::swap(&mut evaluation.products, &mut data.products);
        for instance in &instances.bodies[first + offset..] {
            let Some(body) = demanded(&evaluation.checker.typed, instance.def) else {
                continue;
            };
            let source = body.source();
            let query::Access::Complete(checker) = &mut evaluation.checker else {
                unreachable!()
            };
            let arguments = instance.erased_arguments(&mut checker.typed.types)?;
            let item = checker.typed.types.intern(Shape::Item(
                instance.def,
                instance.signature,
                arguments,
                store::List::EMPTY,
            ));
            evaluation
                .control
                .get_or_insert_with(Box::default)
                .calls
                .push((source, ConstantFrame::Callable(item)));
            for &id in &body.inline {
                if data
                    .imported_inline
                    .as_ref()
                    .is_some_and(|values| values.contains_key(&(instance.def, id)))
                {
                    continue;
                }
                let mut steps = 1_000_000;
                let (value, skipped) =
                    evaluation.execute_inline_payload(source, id, &mut steps, true)?;
                if skipped {
                    data.imported_empty_repeats
                        .get_or_insert_with(Box::default)
                        .insert((instance.symbol, id));
                    continue;
                }
                let inline = &evaluation
                    .checker
                    .typed
                    .imported_inline
                    .as_ref()
                    .ok_or(Missing("imported inline"))?[&id];
                let owner = if inline.shared_promotion() {
                    instance.def
                } else {
                    instance.symbol
                };
                values.push((source, value.value));
                data.imported_inline
                    .get_or_insert_with(Box::default)
                    .insert((owner, id), value);
            }
            evaluation
                .control
                .as_mut()
                .ok_or(Missing("constant evaluation control state"))?
                .calls
                .pop();
        }
        data.products = evaluation.products;
        self.typed.data = Some(data);
        self.prepare_applications()?;
        self.prepare_retained_constant_storage()?;
        Ok(values)
    }
}

fn materialize_graph(
    typed: &TypedCrate,
    products: &mut products::Products,
    graph: &super::super::metadata::ValueGraph,
    def: DefId,
) -> crate::names::metadata::WireResult<Value> {
    if let Some(&value) = products.imported.get(&def) {
        return Ok(value);
    }
    let (nodes, fields) = graph.graph_size();
    let value = graph.materialize(typed, products.storage(false))?;
    products.admit_graph(nodes, fields);
    products.imported.insert(def, value);
    Ok(value)
}

impl TypedCrate {
    pub(in crate::names::types) fn has_imported_constant(&self, def: DefId) -> bool {
        self.imported_constants.contains_key(&def)
            || !self.imported_statics.contains_key(&def)
                && self.imported_value_graphs.contains_key(&def)
    }

    pub(in crate::names::types) fn retain_imported_constants(
        &mut self,
        graph: &Graph,
    ) -> Result<()> {
        if self.imported_constants.is_empty() && self.imported_value_graphs.is_empty() {
            return Ok(());
        }
        let mut data = self.data.take().unwrap_or_default();
        data.imported = std::mem::take(&mut self.imported_constants);
        let mut pending: Vec<_> = self.imported_value_graphs.keys().copied().collect();
        pending.sort_unstable();
        for def in pending {
            if matches!(graph.def(def).kind, crate::names::Kind::Static) {
                continue;
            }
            let values = &self.imported_value_graphs[&def];
            let value = materialize_graph(self, &mut data.products, values, def)
                .map_err(|message| graph.project_type_diagnostic(FileId::new(0), 0, message))?;
            data.imported.insert(
                def,
                TypedValue {
                    ty: values.ty,
                    value,
                },
            );
        }
        data.products.imported = HashMap::default();
        self.data = Some(data);
        self.imported_value_graphs = HashMap::default();
        Ok(())
    }
}
