use super::super::{BorrowKind, DereferenceUse, LocalId, Projection, SliceProjection};
use super::model::{Binary, Cmp};
use super::{
    Address, BlockId, Body, Builder, Callee, End, Instruction, Layout, LocalRole, Lower, Memory,
    Operand, Place, Primitive, Procedure, ProjectionKind, Rvalue, Shape, Slot, Symbol, Terminator,
    Ty, TypeId, UNIT, ValueId,
};
use crate::names::types::ir::lowir::LowerResult;
use crate::names::types::store::Region;
use crate::source::Missing;

// A direct reborrow can take a snapshot of the wide pointer itself at
// the dereference. Every other consumer needs the projected address.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Demand {
    Unused,
    SliceBorrow(ValueId),
    Address,
}

const USED: u8 = 1;
const DIRECT_STORE: u8 = 2;
const DIRECT_THIN_ADDRESS: u8 = 4;
const DEREFERENCED: u8 = 8;
const MULTIPLE_DEREFERENCES: u8 = 16;
const RETURNED: u8 = 32;
const FORWARDED: u8 = 64;
const ADDRESS_CAST: u8 = 128;

impl Lower<'_> {
    pub(super) fn read_slice_cursor(
        &mut self,
        body: &Body,
        place: Place,
        value: ValueId,
        ty: TypeId,
        build: &mut Builder,
    ) -> LowerResult<()> {
        let layout = self.object_layout(ty).ok_or(Missing("aggregate layout"))?;
        let source = self
            .address(body, place, build)?
            .ok_or(Missing("addressable place"))?;
        debug_assert!(source.align >= layout.align());
        let target = build.object(layout.size, layout.align());
        self.objects.insert(value, target);
        let pointer = build.memory_address(source.memory);
        let result = build.memory_address(Memory::Slot(target));

        let symbol = Symbol::ReadSliceCursor;
        let signature = if let Some((signature, shared)) = self.slice_read {
            debug_assert_eq!((layout.size, layout.align()), (shared.size, shared.align()));
            signature
        } else {
            // Every slice cursor stores a wide reference with the same ABI.
            let signature = self
                .program
                .signature([Ty::Ptr, Ty::Ptr], Ty::Void, false)?;
            self.slice_read = Some((signature, layout));
            self.program.slice_read_ordinal = Some(self.program.intrinsic_ordinals.len());
            self.demand(symbol);
            signature
        };
        build.call(
            Callee::Direct(symbol),
            signature,
            Ty::Void,
            [result, pointer],
        );
        Ok(())
    }

    pub(super) fn slice_read_procedure(&self) -> LowerResult<Procedure> {
        let (signature, layout) = self.slice_read.ok_or(Missing("slice read signature"))?;
        let mut build = Builder::new(1);
        build.copy_object(
            layout.size,
            layout.align(),
            Memory::Pointer(Operand::parameter(1)),
            Memory::Pointer(Operand::parameter(0)),
        );
        build.end(End::Return(None));
        Ok(Procedure {
            symbol: Symbol::ReadSliceCursor,
            signature,
            body: Some(build.body),
        })
    }

    pub(super) fn object_storage_tail(&self, ty: TypeId) -> Option<TypeId> {
        self.source
            .aggregates
            .terminal_storage(&self.source.types, ty)
            .filter(|&tail| matches!(self.source.types.get(tail), Shape::Object(..)))
    }

    pub(super) fn wide_reference(&self, ty: TypeId) -> bool {
        let ty = self.source.types.storage_base(ty);
        matches!(self.source.types.get(ty), Shape::Reference(_, _, pointee)
            if !self.source.types.thin_pointee(pointee))
    }

    pub(super) fn wide_pointer(&self, ty: TypeId) -> bool {
        let ty = self.source.types.storage_base(ty);
        matches!(self.source.types.get(ty), Shape::Reference(_, _, pointee) | Shape::Pointer(_, pointee)
            if !self.source.types.thin_pointee(pointee))
    }

    pub(super) fn place_type(&self, body: &Body, place: Place) -> LowerResult<TypeId> {
        let model = &self.source.model;
        Ok(match place {
            Place::Local(id) => model.locals(body)[id.index()].ty,
            Place::Temporary(id) => model.value(body, id).ty,
            Place::Projection(id) => model.projection(body, id).ty,
            Place::Static(def) => {
                if let Some(info) = self.statics.imports.get(&def) {
                    info.ty
                } else {
                    self.source
                        .data
                        .as_ref()
                        .ok_or(Missing("static data"))?
                        .named(def)?
                        .value
                        .ty
                }
            }
        })
    }

    pub(super) fn demand_projections(&mut self, body: &Body, order: &[BlockId]) -> LowerResult<()> {
        self.addressed.clear();
        let model = &self.source.model;
        let projections = &model.projections[body.projections.indices()];
        if !projections.iter().any(|p| {
            matches!(
                p.kind,
                ProjectionKind::Dereference { .. } | ProjectionKind::OwnedDeref { .. }
            )
        }) {
            return Ok(());
        }
        self.addressed.resize(projections.len(), Demand::Unused);
        let reborrow = self.generator_result.is_none()
            && !body.deferred_locals
            && !body.has(Body::CAPTURE_RECEIVER);
        let mark = |addressed: &mut [Demand], place| {
            if let Place::Projection(id) = place {
                addressed[id.index()] = Demand::Address;
            }
        };
        let blocks = model.blocks(body);
        for &id in order {
            for statement in model.statements(&blocks[id.index()]) {
                let place = match statement.kind {
                    Instruction::Eval(id) => match model.value(body, id).kind {
                        Rvalue::Read(place, _)
                            if self.native[model.value(body, id).ty.index()]
                                .ok_or(Missing("native projection type"))?
                                .0
                                != Ty::Void
                                || matches!(
                                    self.source.types.get(model.value(body, id).ty),
                                    Shape::Item(..)
                                ) =>
                        {
                            place
                        }
                        Rvalue::Borrow(Place::Projection(view), _)
                            if reborrow
                                && (self.program.hosted()
                                    || self.reference_uses.get(id.index())
                                        == Some(&DIRECT_THIN_ADDRESS))
                                && self.addressed[view.index()] == Demand::Unused
                                && self.slice_reborrow(body, &projections[view.index()], id)? =>
                        {
                            self.addressed[view.index()] = Demand::SliceBorrow(id);
                            continue;
                        }
                        Rvalue::Borrow(place, _)
                        | Rvalue::VariantTest(place, _)
                        | Rvalue::RangeTest(place, _)
                        | Rvalue::SliceTest(place, ..)
                        | Rvalue::Length(place)
                        | Rvalue::TextTest(place, _) => place,
                        _ => continue,
                    },
                    Instruction::Store(place, value)
                        if self.native[model.value(body, value).ty.index()]
                            .ok_or(Missing("native projection type"))?
                            .0
                            != Ty::Void =>
                    {
                        place
                    }
                    Instruction::Probe(place) | Instruction::BindView(_, place) => place,
                    Instruction::Destroy(id) => model.destruction.operations[id as usize].place,
                    Instruction::ProbeValue(place)
                        if self.native[self.place_type(body, place)?.index()]
                            .is_none_or(|(ty, _)| ty != Ty::Void) =>
                    {
                        place
                    }
                    Instruction::Project(id)
                        if matches!(
                            projections[id.index()].kind,
                            ProjectionKind::Dereference {
                                usage: DereferenceUse::SelectedVariant | DereferenceUse::Wildcard,
                                ..
                            }
                        ) =>
                    {
                        Place::Projection(id)
                    }
                    Instruction::Project(id)
                        if matches!(projections[id.index()].base, Place::Static(_))
                            && matches!(
                                projections[id.index()].kind,
                                ProjectionKind::Dereference {
                                    usage: DereferenceUse::Place,
                                    ..
                                }
                            ) =>
                    {
                        Place::Projection(id)
                    }
                    Instruction::Project(id)
                        if matches!(
                            projections[id.index()].kind,
                            ProjectionKind::Index { .. } | ProjectionKind::Slice(_)
                        ) =>
                    {
                        projections[id.index()].base
                    }
                    _ => continue,
                };
                mark(&mut self.addressed, place);
            }
        }
        for (index, projection) in projections.iter().enumerate().rev() {
            if self.addressed[index] != Demand::Unused {
                mark(&mut self.addressed, projection.base);
            }
        }
        Ok(())
    }

    fn slice_reborrow(&self, body: &Body, view: &Projection, id: ValueId) -> LowerResult<bool> {
        // A subslice, an array coercion or a change of trait object may
        // need new metadata. Only relay an identical slice or str view.
        Ok(matches!(view.kind, ProjectionKind::Dereference { .. })
            && matches!(
                self.source.types.get(view.ty),
                Shape::Slice(_) | Shape::Primitive(Primitive::Str)
            )
            && matches!(view.base, Place::Local(_) | Place::Temporary(_))
            && self
                .source
                .pointer_target(self.source.model.value(body, id).ty)
                == Some(view.ty)
            && self
                .source
                .pointer_target(self.place_type(body, view.base)?)
                == Some(view.ty))
    }

    pub(super) fn prepare_spills(&mut self, body: &Body) {
        self.spills.clear();
        self.zero_locals.clear();
        self.reference_uses.clear();
        if let Some(slots) = &mut self.reference_slots {
            slots.clear();
        }
        if body.has(Body::POINTER_SNAPSHOTS) {
            self.mark_reference_uses(body);
        }
        if !body.has(Body::BORROWS) {
            return;
        }
        let model = &self.source.model;
        self.zero_locals.resize(model.locals(body).len(), false);
        self.spill_roots.clear();
        for projection in &model.projections[body.projections.indices()] {
            let root = if matches!(projection.kind, ProjectionKind::Dereference { .. }) {
                None
            } else {
                spill_root(&self.spill_roots, projection.base)
            };
            self.spill_roots.push(root);
        }
        for value in &model.values[body.values.indices()] {
            if let Rvalue::Borrow(place, _) = value.kind
                && let Some(root) = spill_root(&self.spill_roots, place)
            {
                let root = match root {
                    Place::Local(id) => match model.locals(body)[id.index()].role {
                        // A temporary's local names the storage of its value.
                        // Specialization can turn a generic value into a scalar.
                        LocalRole::Temporary(Some(value)) => Place::Temporary(value),
                        _ => root,
                    },
                    _ => root,
                };
                match root {
                    Place::Temporary(id)
                        if self.object_layout(model.value(body, id).ty).is_none()
                            && !model
                                .promoted_temporaries
                                .contains_key(&(body.values.first() + id.index())) =>
                    {
                        self.spills.insert(id, None);
                    }
                    Place::Local(id) => self.zero_locals[id.index()] = true,
                    _ => {}
                }
            }
        }
        if body.has(Body::DESTRUCTION) {
            for block in model.blocks(body) {
                for statement in model.statements(block) {
                    if let Instruction::BindView(_, Place::Temporary(id)) = statement.kind
                        && self.object_layout(model.value(body, id).ty).is_none()
                    {
                        self.spills.entry(id).or_insert(None);
                    }
                }
            }
        }
    }

    fn mark_reference_uses(&mut self, body: &Body) {
        let model = &self.source.model;
        let uses = &mut self.reference_uses;
        uses.resize(body.values.indices().len(), 0);
        let mark = |uses: &mut [u8], value: ValueId| uses[value.index()] |= USED;
        let use_place = |uses: &mut [u8], place: Place| {
            if let Place::Temporary(value) = place {
                mark(uses, value);
            }
        };
        for block in model.blocks(body) {
            let mut previous: Option<(ValueId, ValueId)> = None;
            for statement in model.statements(block) {
                match statement.kind {
                    Instruction::Eval(id) => {
                        if let Rvalue::Constrain(input) = model.value(body, id).kind
                            && let Some((producer, alias)) = previous
                            && input == alias
                        {
                            previous = Some((producer, id));
                        } else {
                            previous = Some((id, id));
                        }
                    }
                    Instruction::Store(place, value) => {
                        mark(uses, value);
                        if matches!(place, Place::Local(_))
                            && let Some((producer, alias)) = previous
                            && value == alias
                        {
                            uses[producer.index()] |= DIRECT_STORE;
                        }
                        previous = None;
                    }
                    Instruction::BindView(_, place)
                    | Instruction::Probe(place)
                    | Instruction::ProbeValue(place) => {
                        use_place(uses, place);
                        previous = None;
                    }
                    // An SSA result remains available across cleanup at the
                    // end of a block expression, including a saved borrow.
                    Instruction::Live(_)
                    | Instruction::Dead(_)
                    | Instruction::EndStorage { .. }
                    | Instruction::EndBorrowedTemporary(_)
                    | Instruction::Destroy(_)
                    | Instruction::DestroyParts(_)
                    | Instruction::DropFlag(_, _) => {}
                    _ => previous = None,
                }
            }
            if let Terminator::Return(value) = block.terminator {
                uses[value.index()] |= RETURNED;
            }
        }
        for projection in &model.projections[body.projections.indices()] {
            if matches!(
                projection.kind,
                ProjectionKind::Dereference {
                    usage: DereferenceUse::CastAddress,
                    ..
                }
            ) {
                continue;
            }
            use_place(uses, projection.base);
            if let Place::Temporary(value) = projection.base
                && matches!(projection.kind, ProjectionKind::Dereference { .. })
            {
                let flags = &mut uses[value.index()];
                if *flags & DEREFERENCED != 0 {
                    *flags |= MULTIPLE_DEREFERENCES;
                }
                *flags |= DEREFERENCED;
            }
        }
        // Walk definitions backwards so constraints pass a later use back to
        // their input without giving an unused alias its own snapshot.
        let forwards_captured_result = body.has(Body::CAPTURE_RECEIVER)
            && matches!(self.source.types.get(body.result), Shape::Reference(_, region, _) if region != Region::Static);
        for (index, value) in model.values[body.values.indices()].iter().enumerate().rev() {
            match value.kind {
                Rvalue::Borrow(place, _) => {
                    // A returned reborrow can forward the address from a
                    // closure environment or from a callable object.
                    if uses[index] & RETURNED != 0
                        && let Place::Projection(id) = place
                        && let Projection {
                            base: Place::Temporary(input),
                            kind: ProjectionKind::Dereference { .. },
                            ..
                        } = model.projection(body, id)
                    {
                        let types = &self.source.types;
                        let virtual_call = matches!(model.value(body, *input).kind,
                        Rvalue::Call { callee, .. } if matches!(
                            types.get(types.callable_leaf(model.value(body, callee).ty)),
                            Shape::Object(..)
                        ));
                        // An explicit index borrow can be reborrowed again
                        // to fit the function's result lifetime.
                        let index_reborrow = matches!(model.value(body, *input).kind,
                            Rvalue::Borrow(Place::Projection(id), _)
                                if index_result_projection(model, body, id));
                        if forwards_captured_result || virtual_call || index_reborrow {
                            uses[input.index()] |= RETURNED;
                        }
                    }
                    use_place(uses, place);
                }
                Rvalue::Read(place, _) => use_place(uses, place),
                Rvalue::Repeat(input) => uses[input.index()] |= DIRECT_THIN_ADDRESS,
                Rvalue::Cast(super::super::Cast::RawPointer, input) => {
                    uses[input.index()] |= DIRECT_THIN_ADDRESS | ADDRESS_CAST;
                }
                Rvalue::Cast(super::super::Cast::ReferenceUnsize, input) => {
                    uses[input.index()] |= DIRECT_THIN_ADDRESS;
                }
                Rvalue::Constrain(input) => {
                    uses[input.index()] |= uses[index]
                        & (USED
                            | DIRECT_THIN_ADDRESS
                            | DEREFERENCED
                            | RETURNED
                            | ADDRESS_CAST
                            | FORWARDED);
                }
                Rvalue::Aggregate(id) => {
                    let fields = model.aggregates[id as usize].fields.clone();
                    for &(_, input) in &model.fields[fields.start as usize..fields.end as usize] {
                        uses[input.index()] |= DIRECT_THIN_ADDRESS;
                    }
                }
                Rvalue::Call {
                    signature,
                    callee,
                    args,
                    forward_call_arguments,
                    ..
                } => {
                    let arguments = model.call_operands(args);
                    let arity = arguments.len();
                    let fixed = match self.source.types.get(signature) {
                        Shape::Function {
                            variadic: true,
                            parameters,
                            ..
                        } => self.source.types.lists.get(parameters).len(),
                        _ => arity,
                    };
                    let callee = self
                        .source
                        .types
                        .callable_leaf(model.value(body, callee).ty);
                    let callee_type = self.source.types.get(callee);
                    let symbolic_inputs = if let Shape::Item(def, ..) = callee_type {
                        self.source
                            .symbolic_inputs
                            .get(&def)
                            .map(|&list| self.source.types.lists.get(list))
                    } else {
                        None
                    };
                    let closure_inputs = if let Shape::Closure(_, signature, ..) = callee_type
                        && self.source.types.has_regions(signature)
                    {
                        let Shape::Function { parameters, .. } = self.source.types.get(signature)
                        else {
                            unreachable!()
                        };
                        let inputs = self.source.types.lists.get(parameters);
                        Some((arity.saturating_sub(inputs.len()), inputs))
                    } else {
                        None
                    };
                    let field_start =
                        match callee_type {
                            Shape::Item(def, _, arguments, ..)
                                if arguments != crate::names::types::store::List::EMPTY =>
                            {
                                self.source.aggregates.constructors.get(&def).map(
                                    |&(_, variant)| {
                                        self.source.aggregates.variants[variant as usize]
                                            .fields
                                            .start as usize
                                    },
                                )
                            }
                            _ => None,
                        };
                    for (index, &input) in arguments.iter().enumerate() {
                        let schema = symbolic_inputs
                            .and_then(|inputs| inputs.get(index).copied())
                            .or_else(|| {
                                field_start
                                    .map(|start| self.source.aggregates.fields[start + index].ty)
                            });
                        let shared_input = closure_inputs.and_then(|(offset, inputs)| {
                            inputs.get(index.checked_sub(offset)?)
                        }).is_some_and(|&ty| {
                            matches!(self.source.types.get(ty), Shape::Reference(_, Region::Pending(region), _)
                                if crate::names::types::body::closure::is_shared_input(region))
                        });
                        // A constructor can consume a returned pointer
                        // directly. A generic call can also shorten a fresh
                        // shared borrow without changing its address.
                        let generic_input = schema.is_some_and(|ty| {
                            matches!(
                                self.source.types.get(ty),
                                Shape::Parameter(..) | Shape::Projection(..)
                            )
                        });
                        let call = forward_call_arguments || field_start.is_some();
                        let borrow = generic_input && field_start.is_none() || shared_input;
                        if (call || borrow)
                            && let Some(source) =
                                forwarded_address(model, body, input, call, borrow)
                        {
                            uses[source.index()] |= FORWARDED;
                            if source != input {
                                uses[input.index()] |= DIRECT_THIN_ADDRESS;
                            }
                        } else if index >= fixed
                            || index == 0 && matches!(callee_type, Shape::Object(..))
                            || shared_input
                            || generic_input
                        {
                            uses[input.index()] |= DIRECT_THIN_ADDRESS;
                        } else {
                            mark(uses, input);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    pub(super) fn reference_snapshot(&self, body: &Body, id: ValueId) -> LowerResult<bool> {
        let Some(&uses) = self.reference_uses.get(id.index()) else {
            return Ok(false);
        };
        let address_cast = uses & ADDRESS_CAST != 0;
        let uses = uses & !ADDRESS_CAST;
        if uses & DIRECT_STORE != 0 || uses & (USED | DIRECT_THIN_ADDRESS | RETURNED) == 0 {
            return Ok(false);
        }
        if self.spills.contains_key(&id)
            || self
                .source
                .model
                .promoted_temporaries
                .contains_key(&(body.values.first() + id.index()))
        {
            return Ok(false);
        }
        let model = &self.source.model;
        let value = model.value(body, id);
        match self.source.types.get(value.ty) {
            Shape::Reference(..) => {}
            Shape::Pointer(..) if uses & DEREFERENCED != 0 => {
                return Ok(match value.kind {
                    Rvalue::Call {
                        symbolic_result: false,
                        ..
                    } => true,
                    Rvalue::Constant(def) if !self.statics.imports.is_empty() => {
                        self.constant_points_to_imported_static(def)?
                    }
                    _ => false,
                });
            }
            _ => return Ok(false),
        }
        if uses == (USED | DEREFERENCED | FORWARDED) && !self.wide_reference(value.ty) {
            return Ok(false);
        }
        // These consumers can use the already computed thin address.
        if !self.wide_reference(value.ty)
            && let Rvalue::Borrow(_, borrow) = value.kind
            && (uses == DIRECT_THIN_ADDRESS
                || matches!(
                    borrow,
                    BorrowKind::SharedReceiver
                        | BorrowKind::MutableReceiver
                        | BorrowKind::SharedComparison
                ))
        {
            return Ok(false);
        }
        Ok(match value.kind {
            Rvalue::InlineConstant(_) if uses == RETURNED && !self.wide_reference(value.ty) => {
                false
            }
            Rvalue::Borrow(Place::Temporary(temp), _)
                if uses & (USED | RETURNED) == RETURNED && !self.wide_reference(value.ty) =>
            {
                // A promoted address can flow directly to the return.
                !model
                    .promoted_temporaries
                    .contains_key(&(body.values.first() + temp.index()))
            }
            Rvalue::Borrow(_, BorrowKind::SharedCapturedPlace) => uses & RETURNED == 0,
            Rvalue::Borrow(_, BorrowKind::MutableCapturedPlace) => true,
            Rvalue::Borrow(Place::Projection(projection), _) => {
                !matches!(
                    model.projection(body, projection).kind,
                    ProjectionKind::Dereference { raw: false, .. }
                ) || uses & RETURNED != 0
                    && (body.portable_reborrows || index_result_projection(model, body, projection))
            }
            Rvalue::Call {
                symbolic_result,
                callee,
                signature,
                ..
            } => {
                let types = &self.source.types;
                if address_cast && uses == DIRECT_THIN_ADDRESS && !self.wide_reference(value.ty) {
                    return Ok(false);
                }
                if uses == RETURNED
                    && let Some(layout) = &self.source.caller_layout
                    && matches!(types.get(value.ty), Shape::Reference(false, _, ty) if ty == layout.location)
                {
                    // Returning a caller location forwards its static address.
                    return Ok(false);
                }
                let target = types.callable_leaf(model.value(body, callee).ty);
                if uses & RETURNED != 0 && !self.wide_reference(value.ty) {
                    // A result tied to a call argument retains its usual
                    // reference snapshot. An independent result can flow
                    // through the return reborrow using the call's address.
                    if uses & MULTIPLE_DEREFERENCES == 0
                        && matches!(types.get(target), Shape::Object(..))
                        && let Shape::Function { parameters, result, .. } = types.get(signature)
                        && let Shape::Reference(_, output, _) = types.get(result)
                        && !types.lists.get(parameters).iter().skip(1).any(|&ty| {
                            matches!(types.get(ty), Shape::Reference(_, input, _) if input == output)
                        })
                    {
                        return Ok(false);
                    }
                    let def = self
                        .source
                        .instance_names
                        .get(&body.def)
                        .map_or(body.def, |&(def, _)| def);
                    if uses == RETURNED
                        && matches!(types.get(target), Shape::Closure(_, _, _, UNIT))
                        && crate::names::types::ClosureId::from_symbol(
                            def,
                            self.source.closure_count,
                        )
                        .is_some()
                    {
                        // A nested closure's return can use the address
                        // already produced by the call.
                        return Ok(false);
                    }
                }
                // Value-only virtual invocations can forward a thin shared
                // result directly. Keep the snapshot used by reference
                // arguments and by dereferences in separate blocks.
                let forwarded = uses & MULTIPLE_DEREFERENCES == 0
                    && matches!(types.get(value.ty), Shape::Reference(false, _, target) if types.sized(target))
                    && matches!(types.get(target), Shape::Object(..))
                    && matches!(types.get(signature), Shape::Function { parameters, .. }
                    if types.lists.get(parameters).iter().skip(1).all(|&ty| {
                        ty == UNIT || matches!(types.get(ty), Shape::Primitive(_))
                    }));
                !symbolic_result && !forwarded
            }
            Rvalue::Borrow(..)
            | Rvalue::TextLiteral(..)
            | Rvalue::Constant(_)
            | Rvalue::InlineConstant(_)
            | Rvalue::ImportedInline(_)
            | Rvalue::AssociatedConstant(..)
            | Rvalue::ImportedAssociatedConstant(_) => true,
            _ => false,
        })
    }

    pub(super) fn retain_reference_slot(&mut self, id: ValueId, block: BlockId, slot: Slot) {
        if self.reference_uses[id.index()] & MULTIPLE_DEREFERENCES != 0 {
            self.reference_slots
                .get_or_insert_with(Box::default)
                .insert(id, (block, slot));
        }
    }

    pub(super) fn require_address(
        &mut self,
        body: &Body,
        place: Place,
        build: &mut Builder,
    ) -> LowerResult<Address> {
        if let Some(address) = self.address(body, place, build)? {
            return Ok(address);
        }
        // A zero-sized value still needs a stable, aligned address.
        let model = &self.source.model;
        match model
            .place_root(body, place)
            .ok_or(Missing("addressable place root"))?
        {
            Place::Local(local) => {
                let ty = model.locals(body)[local.index()].ty;
                let align = self.slot_alignment(ty);
                self.slots[local.index()] = Some(build.object(u64::from(align), align));
            }
            Place::Temporary(value) => {
                let ty = model.value(body, value).ty;
                let align = self.slot_alignment(ty);
                let backing = if let Some(operand) = self.values[value.index()] {
                    let native = self.ty(ty).0;
                    let slot = build.slot(native);
                    build.store(native, operand, slot);
                    slot
                } else {
                    build.object(u64::from(align), align)
                };
                self.spills.insert(value, Some(backing));
            }
            _ => unreachable!(),
        }
        self.address(body, place, build)?
            .ok_or(Missing("addressable place"))
    }

    pub(super) fn dereference(
        &mut self,
        body: &Body,
        projection: &Projection,
        build: &mut Builder,
    ) -> LowerResult<Address> {
        if let Some(environment) = self.owned_capture
            && projection.base == Place::Local(LocalId::new(0))
        {
            return Ok(Address::slot(
                self.slots[0].ok_or(Missing("receiver slot"))?,
                self.slot_alignment(environment),
            ));
        }
        let wide = !self.source.types.thin_pointee(projection.ty);
        let pointer = if let Place::Temporary(value) = projection.base
            && !wide
        {
            if let Some(&(block, slot)) = self
                .reference_slots
                .as_ref()
                .and_then(|slots| slots.get(&value))
                && block != build.current
            {
                // A later pattern capture starts a new address computation.
                // Read the saved scrutinee pointer in its capture block.
                build.load(Ty::Ptr, slot)
            } else {
                self.values[value.index()].ok_or(Missing("scalar operand"))?
            }
        } else {
            let address = self
                .address(body, projection.base, build)?
                .ok_or(Missing("addressable place"))?;
            return Ok(self.load_pointee(address, projection.ty, build));
        };
        Ok(Address {
            memory: Memory::Pointer(pointer),
            align: self.pointee_alignment(projection.ty),
            metadata: None,
        })
    }

    pub(super) fn load_pointee(
        &self,
        address: Address,
        target_type: TypeId,
        build: &mut Builder,
    ) -> Address {
        let pointer = build.load_memory(Ty::Ptr, address.memory);
        let metadata = (!self.source.types.thin_pointee(target_type)).then(|| {
            let location = address.offset(build, 8);
            let ty = if self.object_storage_tail(target_type).is_some() {
                Ty::Ptr
            } else {
                Ty::I64
            };
            build.load_memory(ty, location.memory)
        });
        Address {
            memory: Memory::Pointer(pointer),
            align: self.pointee_alignment(target_type),
            metadata,
        }
    }

    pub(super) fn box_payload(
        &self,
        address: Address,
        owner: TypeId,
        field: u32,
        payload: TypeId,
        build: &mut Builder,
    ) -> Address {
        let address = address.offset(build, self.layouts.field_offset(owner, field));
        self.load_pointee(address, payload, build)
    }

    pub(super) fn pointee_alignment(&self, ty: TypeId) -> u32 {
        match self.source.types.get(ty) {
            Shape::Slice(element) => self.layouts.get(element).map_or(1, Layout::align),
            Shape::Primitive(Primitive::Str) | Shape::Foreign(_) => 1,
            _ => self.slot_alignment(ty),
        }
    }

    pub(super) fn borrow(
        &mut self,
        body: &Body,
        place: Place,
        ty: TypeId,
        id: ValueId,
        build: &mut Builder,
    ) -> LowerResult<Option<Operand>> {
        if let Place::Projection(view) = place
            && self.addressed.get(view.index()) == Some(&Demand::SliceBorrow(id))
        {
            // The dereference already captured both words before any
            // intervening assignment to the original wide pointer.
            debug_assert!(self.objects.contains_key(&id));
            return Ok(None);
        }
        let address = self.require_address(body, place, build)?;
        let pointer = build.memory_address(address.memory);
        Ok(if self.wide_pointer(ty) {
            let slot = self.wide_reference_slot(body, place, address, pointer, ty, build)?;
            self.objects.insert(id, slot);
            None
        } else {
            Some(pointer)
        })
    }

    pub(super) fn bind_view(
        &mut self,
        body: &Body,
        local: LocalId,
        place: Place,
        build: &mut Builder,
    ) -> LowerResult<()> {
        let Some(slot) = self.slots[local.index()] else {
            return Ok(());
        };
        let backing = self.guard_values.get(&local).copied();
        let address = if backing.is_some() {
            self.require_address(body, place, build)?
        } else if let Some(address) = self.address(body, place, build)? {
            address
        } else {
            let Place::Temporary(id) = place else {
                unreachable!()
            };
            let ty = self.ty(self.place_type(body, place)?).0;
            let backing = build.slot(ty);
            build.store(
                ty,
                self.values[id.index()].ok_or(Missing("scalar operand"))?,
                backing,
            );
            Address::slot(backing, self.slot_alignment(self.place_type(body, place)?))
        };
        let pointer = build.memory_address(address.memory);
        let pointer = if let Some(backing) = backing {
            let ty = self.source.model.locals(body)[local.index()].ty;
            if let Some(layout) = self.object_layout(ty) {
                let value = self.wide_reference_slot(body, place, address, pointer, ty, build)?;
                build.copy_object(
                    layout.size,
                    layout.align(),
                    Memory::Slot(value),
                    Memory::Slot(backing),
                );
            } else {
                build.store(Ty::Ptr, pointer, backing);
            }
            build.memory_address(Memory::Slot(backing))
        } else {
            pointer
        };
        build.store(Ty::Ptr, pointer, slot);
        Ok(())
    }

    pub(super) fn guard_slot(&mut self, body: &Body, id: u32, build: &mut Builder) -> Slot {
        let model = &self.source.model;
        let views = &model.guards[model.guard_views[id as usize].guard as usize].views;
        if id == views.start {
            // A by-reference capture produces a reference value. The guard
            // accesses its own read-only view of that value's stable slot.
            for view in &model.guard_views[views.start as usize..views.end as usize] {
                if view.by_ref {
                    let ty = model.locals(body)[view.local.index()].ty;
                    let slot = if let Some(layout) = self.object_layout(ty) {
                        build.object(layout.size, layout.align())
                    } else {
                        build.slot(Ty::Ptr)
                    };
                    self.guard_values.insert(view.local, slot);
                }
            }
        }
        build.slot(Ty::Ptr)
    }

    fn wide_reference_slot(
        &mut self,
        body: &Body,
        place: Place,
        address: Address,
        mut pointer: Operand,
        target: TypeId,
        build: &mut Builder,
    ) -> LowerResult<Slot> {
        let (Shape::Reference(_, _, target_type) | Shape::Pointer(_, target_type)) =
            self.source.types.get(target)
        else {
            unreachable!()
        };
        if let Some((_, bounds)) = self.source.object_tail(target_type) {
            let from = self.place_type(body, place)?;
            let mut metadata = address.metadata;
            if self
                .source
                .object_tail(from)
                .is_some_and(|(_, previous)| previous != bounds)
            {
                // Preserve the source borrow before changing its table.
                let borrowed = build.object(16, 8);
                store_wide_with(
                    borrowed,
                    pointer,
                    metadata.ok_or(Missing("wide pointer metadata"))?,
                    Ty::Ptr,
                    build,
                );
                pointer = build.load(Ty::Ptr, borrowed);
                let field = Address::slot(borrowed, 8).offset(build, 8);
                metadata = Some(build.load_memory(Ty::Ptr, field.memory));
            }
            let table = self.object_metadata(from, target_type, bounds, metadata, build)?;
            let slot = build.object(16, 8);
            store_wide_with(slot, pointer, table, Ty::Ptr, build);
            return Ok(slot);
        }
        let length = if let Some(metadata) = address.metadata {
            metadata
        } else {
            let ty = self.place_type(body, place)?;
            let length = self
                .source
                .aggregates
                .tail_array_length(&self.source.types, ty)
                .ok_or(Missing("source array length for wide reference"))?;
            build.int(length.into())
        };
        let slot = build.object(16, 8);
        store_wide(slot, pointer, length, build);
        Ok(slot)
    }

    pub(super) fn slice_projection(
        &self,
        base: Address,
        ty: TypeId,
        selection: SliceProjection,
        build: &mut Builder,
    ) -> LowerResult<Address> {
        let (element, length) = match self.source.types.get(ty) {
            Shape::Array(element, length) => {
                (element, build.int(super::array_length(length).into()))
            }
            Shape::Slice(element) => (element, base.metadata.ok_or(Missing("slice length"))?),
            _ => unreachable!(),
        };
        let stride = self
            .layouts
            .get(element)
            .ok_or(Missing("slice element layout"))?
            .size;
        Ok(match selection {
            SliceProjection::Index(index) => {
                let mut address = base.offset(build, stride * u64::from(index));
                address.metadata = None;
                address
            }
            SliceProjection::FromEnd(count, _) => {
                let count = build.int(count.into());
                let index = build.binary(Binary::Sub, Ty::I64, length, count);
                let offset = build.element_index(index, stride);
                base.indexed(build, offset)
            }
            SliceProjection::Subslice(prefix, suffix) => {
                let excluded = build.int(u128::from(prefix) + u128::from(suffix));
                let length = build.binary(Binary::Sub, Ty::I64, length, excluded);
                let mut address = base.offset(build, stride * u64::from(prefix));
                address.metadata = Some(length);
                address
            }
            SliceProjection::Range(start, end) => {
                let start = self.values[start.index()].ok_or(Missing("slice start"))?;
                let end = self.values[end.index()].ok_or(Missing("slice end"))?;
                let reversed = build.cmp(Cmp::UGt, Ty::I64, start, end);
                let past_end = build.cmp(Cmp::UGt, Ty::I64, end, length);
                let invalid = build.binary(Binary::Or, Ty::I1, reversed, past_end);
                build.guard(invalid);
                let length = build.binary(Binary::Sub, Ty::I64, end, start);
                let mut address = if stride == 0 {
                    base
                } else {
                    let offset = build.element_index(start, stride);
                    base.indexed(build, offset)
                };
                address.metadata = Some(length);
                address
            }
        })
    }
}

pub(super) fn store_wide(slot: Slot, pointer: Operand, length: Operand, build: &mut Builder) {
    store_wide_with(slot, pointer, length, Ty::I64, build);
}

pub(super) fn store_wide_with(
    slot: Slot,
    pointer: Operand,
    value: Operand,
    ty: Ty,
    build: &mut Builder,
) {
    build.store(Ty::Ptr, pointer, slot);
    let metadata = Address::slot(slot, 8).offset(build, 8);
    build.store_memory(ty, value, metadata.memory);
}

// Coercing a returned reference to the lifetime of a constructor field
// can insert a reborrow and a type constraint. A single safe dereference
// preserves the address. Keep the snapshot for raw or repeated dereferences.
fn forwarded_address(
    model: &super::super::Model,
    body: &Body,
    input: ValueId,
    call: bool,
    borrow: bool,
) -> Option<ValueId> {
    let value = match model.value(body, input).kind {
        Rvalue::Constrain(source) => source,
        _ => input,
    };
    match model.value(body, value).kind {
        Rvalue::Call { .. } if call => Some(input),
        Rvalue::Borrow(Place::Projection(id), _) => {
            let Projection {
                base: Place::Temporary(source),
                kind: ProjectionKind::Dereference { raw: false, .. },
                ..
            } = *model.projection(body, id)
            else {
                return None;
            };
            match model.value(body, source).kind {
                Rvalue::Call { .. } if call => Some(source),
                Rvalue::Borrow(_, BorrowKind::Shared) if borrow => Some(source),
                _ => None,
            }
        }
        _ => None,
    }
}

fn index_result_projection(
    model: &super::super::Model,
    body: &Body,
    id: super::super::ProjectionId,
) -> bool {
    let projection = model.projection(body, id);
    matches!(projection.kind, ProjectionKind::Dereference { .. })
        && matches!(projection.base, Place::Temporary(input)
            if matches!(model.value(body, input).kind, Rvalue::Call { index_result: true, .. }))
}

fn spill_root(roots: &[Option<Place>], place: Place) -> Option<Place> {
    match place {
        Place::Temporary(_) | Place::Local(_) => Some(place),
        Place::Projection(id) => roots[id.index()],
        Place::Static(_) => None,
    }
}
