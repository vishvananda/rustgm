//! Callable demands come from executable uses and typed constant storage graphs.
mod arithmetic_guards;
mod compare_dependencies;
use crate::support::hash::HashSet;
use crate::{
    abi::layout::Layouts,
    body::{
        self,
        ir::{Body, Rvalue},
    },
    sema::{
        model::{Cast, Declarations},
        values::{Constant, LocationId, Origin, Reader, View},
    },
    types::{
        Kind, TypeId,
        instance::Instance,
        unsizing::{CoercionStep, Conversion},
    },
};

#[derive(Default)]
pub(super) struct Dependencies {
    values: HashSet<(TypeId, Constant)>,
    locations: HashSet<LocationId>,
    steps: usize,
}
mod lane_dependencies;
mod ptr_values;
mod subtraction_dependencies;
mod tag_dependencies;
mod wrapping_dependencies;
enum Work {
    Value(TypeId, Constant),
    Location(LocationId),
}
#[derive(Clone, Copy)]
pub(super) struct FutureDemand {
    pub instance: Instance,
    /// Actual Call/Reify operation, not merely another value of the same type.
    pub site: crate::body::ir::ValueId,
}
#[cfg(test)]
const _: [(); 8] = [(); size_of::<FutureDemand>()];
/// A coarse runaway guard on one program's future operation demands: a
/// whole-graph build polls hundreds of thousands of generated futures.
const FUTURE_DEMAND_LIMIT: usize = 1 << 24;
#[cfg(test)]
const _: [(); 4] = [(); size_of::<Instance>()];

#[derive(Default)]
pub(super) struct FutureDemands {
    pub requests: Vec<FutureDemand>,
}

pub(super) struct Demands {
    pub adapters: Vec<crate::body::invocation_entries::Entry>,
    pub closures: Vec<TypeId>,
    pub calls: Vec<Instance>,
    pub object_types: Vec<TypeId>,
    pub futures: Option<Box<FutureDemands>>,
}
#[cfg(test)]
const _: [(); 104] = [(); size_of::<Demands>()];

#[derive(Default)]
struct Discovered {
    adapters: Vec<crate::body::invocation_entries::Entry>,
    closures: Vec<TypeId>,
    calls: Vec<Instance>,
    reified: Vec<Instance>,
    selectors: Vec<crate::body::ir::ValueId>,
    layouts: Vec<crate::body::ir::ValueId>,
    tables: Vec<(TypeId, TypeId)>,
    captured: Vec<(TypeId, [Option<crate::body::invocation_entries::Entry>; 3])>,
    upcasts: Vec<(TypeId, TypeId)>,
    operators: Vec<(TypeId, crate::support::call_traits::CallTrait, TypeId)>,
    futures: Option<Box<FutureDemands>>,
    invocation_locations: u8,
}

#[cfg(test)]
const _: [(); 256] = [(); size_of::<Discovered>()];

/// A body-local pointer may never appear in a public signature or own any
/// fields itself. Publish just its already selected nominal/tuple metadata
/// tail before native representation starts reading immutable shapes.
fn prepare_value_metadata(facts: &mut Declarations, ty: TypeId) -> Result<(), &'static str> {
    use crate::types::aggregate::MetadataPreparation;
    let Some(
        Kind::Reference { referent, .. }
        | Kind::Pointer {
            pointee: referent, ..
        },
    ) = facts.types.kind(ty)
    else {
        return Ok(());
    };
    if facts.types.is_sized(referent) == Some(true)
        || !matches!(
            facts.types.kind(referent),
            Some(Kind::Adt(..) | Kind::Tuple(_))
        )
    {
        return Ok(());
    }
    match facts
        .aggregates
        .prepare_physical_metadata(&mut facts.types, referent)?
    {
        MetadataPreparation::Ready => Ok(()),
        MetadataPreparation::Fields(_) => {
            Err("pointer representation requires completed storage-tail fields")
        }
        MetadataPreparation::Unresolved(_) => {
            Err("pointer representation requires a normalized storage tail")
        }
    }
}

fn runtime_layout_kind(
    facts: &Declarations,
    kind: crate::support::bindings::SourceIntrinsic,
) -> bool {
    matches!(kind, crate::support::bindings::SourceIntrinsic::Layout(_))
        || crate::sema::compiler_items::zeroing_contract::is_runtime_assertion(facts, kind)
}

/// Classify only an actual direct operation, never a reified/Invoke target.
/// Registry identity and signature data do not supply its later execution proof.
fn source_call(
    report: &crate::resolve::expansion::Report,
    facts: &Declarations,
    body: &Body,
    value: &crate::body::ir::Value,
    ty: TypeId,
) -> Result<Option<crate::support::bindings::SourceIntrinsic>, &'static str> {
    use crate::support::bindings::SourceIntrinsic;
    let Rvalue::Call {
        signature,
        arguments,
        ..
    } = value.kind
    else {
        return Ok(None);
    };
    let Some(Kind::FunctionItem { item, .. }) = facts.types.kind(ty) else {
        return Ok(None);
    };
    let Some(catalog) = facts.source_bindings.as_deref() else {
        return Ok(None);
    };
    match catalog.intrinsic_kind(crate::resolve::model::DefId(item.0))? {
        Some(kind @ SourceIntrinsic::Declaration(identity)) if identity.name() == "va_arg" => {
            let Some(read) =
                crate::body::vararg::read_call(Reader::new(facts), &facts.types, body, value, ty)?
            else {
                return Ok(None);
            };
            catalog.require_vararg_report(report, facts, &read.selected, body.source)?;
            Ok(Some(kind))
        }
        Some(kind @ (SourceIntrinsic::ConstEvalSelect | SourceIntrinsic::DiscriminantValue)) => {
            Ok(Some(kind))
        }
        Some(kind) if runtime_layout_kind(facts, kind) => {
            layout_call(report, facts, body, value, ty, kind, (signature, arguments))?;
            Ok(Some(kind))
        }
        Some(kind) if crate::sema::compiler_items::scalar_arithmetic(kind) => {
            subtraction_dependencies::require(report, facts, body, value, ty).map(|()| Some(kind))
        }
        Some(kind) if crate::sema::compiler_items::SimdOperation::of(kind).is_some() => {
            lane_dependencies::require(report, facts, body, value, ty).map(|()| Some(kind))
        }
        Some(kind) if crate::sema::compiler_items::assume_contract::is_assumption(kind) => catalog
            .require_assume_call(report, facts, body.source, ty, (signature, value.ty))
            .map(|()| Some(kind)),
        Some(SourceIntrinsic::ArithOffset) => {
            wrapping_dependencies::require(report, facts, body, value, ty)
                .map(|()| Some(SourceIntrinsic::ArithOffset))
        }
        Some(SourceIntrinsic::ThreeWayCompare) => {
            compare_dependencies::require(report, facts, body, value, ty)
                .map(|()| Some(SourceIntrinsic::ThreeWayCompare))
        }
        Some(kind @ (SourceIntrinsic::PtrMetadata | SourceIntrinsic::AggregateRawPtr)) => {
            ptr_values::require_operation(report, facts, body, value, ty, kind).map(|()| Some(kind))
        }
        Some(kind) if crate::sema::compiler_items::runtime_check_intrinsic(kind) => {
            runtime_check(facts, body, value, ty, signature, arguments).map(|()| Some(kind))
        }
        Some(kind @ (SourceIntrinsic::Transmute | SourceIntrinsic::TransmuteUnchecked)) => {
            transmute_call(report, facts, body, value, ty, (signature, arguments))?;
            Ok(Some(kind))
        }
        Some(SourceIntrinsic::CallerLocation) => {
            caller_location_call(report, facts, body, value, (ty, signature, arguments))
                .map(|()| Some(SourceIntrinsic::CallerLocation))
        }
        Some(SourceIntrinsic::Abort) => {
            let selection = Reader::new(facts)
                .source_abort(Instance::new(&facts.types, ty)?, body.source)?
                .ok_or("source abort lost its dependency descriptor")?;
            catalog.require_abort_report(report, facts, &selection)?;
            if body.const_context
                || signature != selection.signature
                || value.ty != TypeId::NEVER
                || !body
                    .arguments
                    .get(arguments.start as usize..arguments.end as usize)
                    .is_some_and(<[crate::body::ir::ValueId]>::is_empty)
            {
                return Err("source abort dependency differs from its exact runtime Call");
            }
            Ok(Some(SourceIntrinsic::Abort))
        }
        Some(kind @ SourceIntrinsic::Declaration(_))
            if let Some(name) = Reader::new(facts)
                .source_direct_intrinsic(crate::resolve::model::DefId(item.0))? =>
        {
            declared_intrinsic_call(catalog, report, facts, body, value, ty, name)?;
            Ok(Some(kind))
        }
        _ => Ok(None),
    }
}

fn declared_intrinsic_call(
    catalog: &crate::sema::compiler_items::Catalog,
    report: &crate::resolve::expansion::Report,
    facts: &Declarations,
    body: &Body,
    value: &crate::body::ir::Value,
    ty: TypeId,
    name: &str,
) -> Result<(), &'static str> {
    use crate::sema::compiler_items::{bit_counts, boxed_write, bytewise, swap_contract};
    if bit_counts::named(name).is_some() {
        let selected = catalog
            .bit_count(facts, Instance::new(&facts.types, ty)?, body.source)?
            .ok_or("source bit operation lost its checked declaration and operands")?;
        catalog.require_bit_count_report(report, facts, &selected)?;
    } else if crate::sema::compiler_items::strict_bodiless_intrinsic(name) {
        catalog.require_provider_report(report)?;
    }
    if name == boxed_write::NAME {
        crate::lower::function::checked_boxed_write(facts, body, value, ty)?;
    }
    if name == bytewise::NAME {
        crate::lower::function::checked_raw_equality(facts, body, value, ty)?;
    }
    if name == swap_contract::NAME {
        catalog.require_provider_report(report)?;
        crate::lower::function::checked_typed_swap(facts, body, value, ty)?;
    }
    if name == "catch_unwind" {
        crate::lower::function::checked_catch_unwind(&facts.types, body, value, ty)?;
    }
    Ok(())
}

fn caller_location_call(
    report: &crate::resolve::expansion::Report,
    facts: &Declarations,
    body: &Body,
    value: &crate::body::ir::Value,
    (ty, signature, arguments): (TypeId, TypeId, crate::body::ir::ValueList),
) -> Result<(), &'static str> {
    let selected = Reader::new(facts)
        .source_caller_location(Instance::new(&facts.types, ty)?, body.source)?
        .ok_or("source caller_location lost its dependency descriptor")?;
    facts
        .source_bindings
        .as_deref()
        .ok_or("source caller_location lost its catalog")?
        .require_caller_location_report(report, facts, &selected)?;
    if signature != selected.signature
        || value.ty != selected.result
        || !body
            .arguments
            .get(arguments.start as usize..arguments.end as usize)
            .is_some_and(<[crate::body::ir::ValueId]>::is_empty)
    {
        return Err("source caller_location dependency differs from its complete direct Call");
    }
    Ok(())
}

fn transmute_call(
    report: &crate::resolve::expansion::Report,
    facts: &Declarations,
    body: &Body,
    value: &crate::body::ir::Value,
    ty: TypeId,
    (signature, arguments): (TypeId, crate::body::ir::ValueList),
) -> Result<(), &'static str> {
    let catalog = facts
        .source_bindings
        .as_deref()
        .ok_or("source transmute lost its catalog")?;
    let selected = Reader::new(facts)
        .source_transmute(Instance::new(&facts.types, ty)?, body.source)?
        .ok_or("source transmute lost its dependency descriptor")?;
    catalog.require_transmute_report(report, facts, &selected)?;
    let [input] = body
        .arguments
        .get(arguments.start as usize..arguments.end as usize)
        .ok_or("source transmute lost its actual argument range")?
    else {
        return Err("source transmute requires one direct value argument");
    };
    if !selected.opened_signature_matches(&facts.types, signature)
        || value.ty != selected.destination
        || body
            .values
            .get(input.0 as usize)
            .is_none_or(|v| v.ty != selected.source)
    {
        return Err("source transmute dependency differs from its complete direct Call");
    }
    Ok(())
}

fn layout_call(
    report: &crate::resolve::expansion::Report,
    facts: &Declarations,
    body: &Body,
    value: &crate::body::ir::Value,
    ty: TypeId,
    kind: crate::support::bindings::SourceIntrinsic,
    (signature, arguments): (TypeId, crate::body::ir::ValueList),
) -> Result<(), &'static str> {
    let catalog = facts
        .source_bindings
        .as_deref()
        .ok_or("runtime layout lost its catalog")?;
    catalog.require_provider_report(report)?;
    let instance = Instance::new(&facts.types, ty)?;
    let result = if matches!(kind, crate::support::bindings::SourceIntrinsic::Layout(_)) {
        catalog
            .layout_selection(facts, instance)?
            .ok_or("runtime layout lost its dependency descriptor")?
            .result_type()
    } else {
        let selected = catalog
            .zeroing(facts, instance, body.source)?
            .ok_or("runtime zero validity lost its checked declaration")?;
        catalog.require_zeroing_report(report, facts, &selected)?;
        if !matches!(
            selected.operation(),
            crate::sema::compiler_items::zeroing_contract::Operation::Assertion(_)
        ) || !selected.opened_matches(facts, signature)
        {
            return Err("source zero validity differs from its opened assertion");
        }
        TypeId::UNIT
    };
    if value.ty != result
        || !matches!(facts.types.kind(ty),Some(Kind::FunctionItem { signature: expected, .. }) if expected == signature)
        || !body
            .arguments
            .get(arguments.start as usize..arguments.end as usize)
            .is_some_and(<[_]>::is_empty)
    {
        return Err("runtime layout differs from its complete checked Call");
    }
    Ok(())
}

fn runtime_check(
    facts: &Declarations,
    body: &Body,
    value: &crate::body::ir::Value,
    ty: TypeId,
    signature: TypeId,
    arguments: crate::body::ir::ValueList,
) -> Result<(), &'static str> {
    let instance = Instance::new(&facts.types, ty)?;
    let (selection, _, _) = Reader::new(facts)
        .source_runtime_check(instance, body.source)?
        .ok_or("source ub_checks lost its dependency descriptor")?;
    if signature != selection.signature
        || value.ty != TypeId::primitive(crate::types::Primitive::Bool)
        || !body
            .arguments
            .get(arguments.start as usize..arguments.end as usize)
            .is_some_and(<[crate::body::ir::ValueId]>::is_empty)
    {
        return Err("source ub_checks dependency differs from its exact direct Call");
    }
    Ok(())
}

impl Discovered {
    fn callable_operand(
        &mut self,
        report: &crate::resolve::expansion::Report,
        facts: &mut Declarations,
        body: &Body,
        index: usize,
        value: &crate::body::ir::Value,
        ty: TypeId,
    ) -> Result<(), &'static str> {
        use crate::support::bindings::SourceIntrinsic;
        match source_call(report, facts, body, value, ty)? {
            Some(kind) if runtime_layout_kind(facts, kind) => {
                self.layouts.push(crate::body::ir::ValueId(
                    u32::try_from(index).map_err(|_| "too many runtime layout values")?,
                ));
            }
            Some(SourceIntrinsic::ConstEvalSelect) => {
                self.selectors.push(crate::body::ir::ValueId(
                    u32::try_from(index).map_err(|_| "too many source selector values")?,
                ));
            }
            Some(SourceIntrinsic::DiscriminantValue) => {
                tag_dependencies::require(report, facts, body, value, ty)?;
            }
            Some(_) => {
                // The classifier returns Some only for an authenticated direct
                // operation. Reification and unsupported declarations return None.
                // Lowering still requires the reached body and operation proof.
            }
            None => {
                if !self.future_operand(facts, body, index, ty)? {
                    let reify = !matches!(value.kind, Rvalue::Call { .. });
                    self.callable(&facts.types, ty, reify.then_some(body))?;
                }
            }
        }
        Ok(())
    }
    fn future_operand(
        &mut self,
        facts: &Declarations,
        body: &Body,
        index: usize,
        ty: TypeId,
    ) -> Result<bool, &'static str> {
        if !matches!(facts.types.kind(ty), Some(Kind::FunctionItem { .. })) {
            return Ok(false);
        }
        let instance = body.callable_target(Instance::new(&facts.types, ty)?);
        let poll = facts
            .primitive_methods
            .as_deref()
            .and_then(|registry| registry.get_future(instance))
            .is_some();
        if !poll
            && crate::sema::coroutine_methods::constructor_definition(facts, instance)?.is_none()
        {
            return Ok(false);
        }
        let (length, capacity) = self.futures.as_deref().map_or((0, 0), |rows| {
            (rows.requests.len(), rows.requests.capacity())
        });
        // A coarse runaway guard; the retained rows are budgeted below.
        if length >= FUTURE_DEMAND_LIMIT {
            return Err("future operation demand count exceeds its runaway limit");
        }
        let growth = crate::support::retained::Growth::vector::<FutureDemand>(length, capacity, 1);
        facts.charge_caller_inputs(
            growth.work.saturating_add(1),
            growth.bytes.saturating_add(if self.futures.is_none() {
                size_of::<FutureDemands>() + size_of::<Discovered>() + size_of::<Demands>()
            } else {
                0
            }),
        )?;
        let site = crate::body::ir::ValueId(
            u32::try_from(index).map_err(|_| "too many actual future operations")?,
        );
        self.futures
            .get_or_insert_default()
            .requests
            .push(FutureDemand { instance, site });
        Ok(true)
    }

    fn conversion(
        &mut self,
        facts: &Declarations,
        body: &Body,
        index: usize,
        conversion: Conversion<TypeId>,
    ) -> Result<(), &'static str> {
        let (concrete, object) = match conversion {
            Conversion::Object { concrete, target } => (concrete, target),
            Conversion::Upcast { source, target } => {
                self.upcasts.push((source, target));
                return Ok(());
            }
            Conversion::Slice(_) => return Ok(()),
            Conversion::Bound { .. } => {
                return Err("bound unsizing reached instance dependencies unresolved");
            }
            Conversion::Nominal { source, target } => {
                let terminal = if body.source.source().is_some() {
                    let row = body.nominal_use(
                        &facts.types,
                        crate::body::ir::ValueId(
                            u32::try_from(index).map_err(|_| "too many nominal conversions")?,
                        ),
                    )?;
                    Reader::new(facts).nominal_terminal(row.source, row.from, row.to)?
                } else {
                    Reader::new(facts).nominal_terminal_plan(source, target)?
                };
                match terminal.step {
                    CoercionStep::Object { concrete, object } => (concrete, object),
                    CoercionStep::Upcast { source, target } => {
                        self.upcasts.push((source, target));
                        return Ok(());
                    }
                    CoercionStep::Slice(_) => return Ok(()),
                    CoercionStep::Nested { .. } => {
                        return Err("nominal conversion dependency requires a pointer terminal");
                    }
                }
            }
        };
        self.tables.push((concrete, object));
        let site = crate::body::ir::ValueId(
            u32::try_from(index).map_err(|_| "too many conversion dependencies")?,
        );
        if let Some(entries) = body
            .closure_calls
            .as_deref()
            .and_then(|entries| entries.conversion(site))
        {
            self.captured.push((concrete, entries));
        }
        Ok(())
    }
    fn collect_tables(
        report: &crate::resolve::expansion::Report,
        facts: &mut Declarations,
        concrete: &mut Vec<Instance>,
        object_types: &mut Vec<TypeId>,
        reified: &mut Vec<Instance>,
        closures: &mut Vec<TypeId>,
        invocation_locations: &mut u8,
    ) -> Result<(), String> {
        let mut captured_signatures = Vec::new();
        for id in crate::sema::vtable_plans::complete_tables(report, facts)? {
            let table = facts
                .objects
                .table(id)
                .ok_or("missing demanded object table")?;
            let shape = facts
                .objects
                .shape(table.shape)
                .ok_or("missing demanded object shape")?;
            for (index, target) in table.methods.iter().enumerate() {
                let Some(target) = target else { continue };
                let slot = shape
                    .slots
                    .get(index)
                    .ok_or("missing demanded object slot")?;
                match *target {
                    crate::sema::vtable_plans::Target::Function(instance) => {
                        concrete.push(instance);
                        let tracked = match slot.method {
                            crate::sema::vtable_plans::Method::Declared(definition) => {
                                facts.recorded_caller_tracking(definition)?
                            }
                            crate::sema::vtable_plans::Method::Callable(_) => false,
                        };
                        if !tracked {
                            reified.push(instance);
                        }
                    }
                    crate::sema::vtable_plans::Target::Callable(callable) => {
                        Self::collect_table_callable(
                            facts,
                            callable.concrete,
                            slot.method,
                            concrete,
                            closures,
                            invocation_locations,
                        )?;
                    }
                    crate::sema::vtable_plans::Target::Captured(entry) => {
                        captured_signatures.push(entry.execution);
                    }
                    crate::sema::vtable_plans::Target::Forwarded(_) => {}
                }
            }
            object_types.push(table.concrete);
        }
        // Table entries retain the conversion's opened signature. Its ABI
        // roots can differ from the closure body's prepared execution roots.
        for signature in captured_signatures {
            body::instantiate::prepare_signature_roots(facts, signature)?;
        }
        Ok(())
    }
    fn collect_table_callable(
        facts: &Declarations,
        ty: TypeId,
        method: crate::sema::vtable_plans::Method,
        concrete: &mut Vec<Instance>,
        closures: &mut Vec<TypeId>,
        invocation_locations: &mut u8,
    ) -> Result<(), &'static str> {
        match facts.types.kind(ty) {
            Some(Kind::FunctionItem { item, .. }) => {
                concrete.push(Instance::new(&facts.types, ty)?);
                if facts.recorded_caller_tracking(crate::resolve::model::DefId(item.0))? {
                    *invocation_locations |= 1 << method.require_callable()? as u8;
                }
            }
            Some(Kind::Closure { .. }) => closures.push(ty),
            _ => {}
        }
        Ok(())
    }
    fn callable(
        &mut self,
        types: &crate::types::Store,
        ty: TypeId,
        reify: Option<&Body>,
    ) -> Result<(), &'static str> {
        match types.kind(ty) {
            Some(Kind::FunctionItem { .. }) => {
                let instance = Instance::new(types, ty)?;
                self.calls.push(instance);
                if let Some(body) = reify {
                    self.reified.push(body.callable_target(instance));
                }
            }
            Some(Kind::Closure { .. }) => self.closures.push(ty),
            _ => {}
        }
        Ok(())
    }
}
impl Dependencies {
    pub(super) fn collect(
        &mut self,
        report: &crate::resolve::expansion::Report,
        facts: &mut Declarations,
        body: &Body,
    ) -> Result<Demands, String> {
        let mut layouts = std::mem::take(&mut facts.layouts);
        let result = self.run(report, facts, &mut layouts, body);
        facts.layouts = layouts;
        let mut result = result?;
        self.arithmetic_guards(report, facts, body, &mut result.calls)?;
        self.prepared(report, facts, Some(body), result)
    }
    pub(super) fn global(
        &mut self,
        report: &crate::resolve::expansion::Report,
        facts: &mut Declarations,
        definition: crate::resolve::model::DefId,
    ) -> Result<Demands, String> {
        let value = Reader::new(facts)
            .definition(definition)
            .ok_or("missing completed global export value")?;
        let ty = facts
            .definitions
            .get(definition.0 as usize)
            .copied()
            .flatten()
            .ok_or("missing global export type")?;
        let mut layouts = std::mem::take(&mut facts.layouts);
        let mut result = Discovered::default();
        let evaluated = self.follow(
            facts,
            &mut layouts,
            vec![Work::Value(ty, value)],
            &mut result,
        );
        facts.layouts = layouts;
        evaluated?;
        self.prepared(report, facts, None, result)
    }
    fn selector_origins(
        &mut self,
        facts: &mut Declarations,
        body: &Body,
        selectors: &[crate::body::ir::ValueId],
        calls: &mut Vec<Instance>,
    ) -> Result<(), String> {
        self.charge(selectors.len())?;
        let mut origins = None;
        for call in selectors {
            let Rvalue::Call { callee, .. } = body.values[call.0 as usize].kind else {
                return Err("source selector dependency lost its actual Call".into());
            };
            let raw = Instance::new(&facts.types, body.values[callee.0 as usize].ty)?;
            let selection = crate::sema::compiler_items::prepare_select(facts, raw)?
                .ok_or("source selector dependency changed its declaration")?;
            let inputs = crate::body::operand_origins::inputs(body, *call, selection.types)?;
            match facts.types.kind(selection.types[2]) {
                Some(Kind::FunctionItem { .. }) => {
                    let origins = origins
                        .get_or_insert_with(|| crate::body::operand_origins::Origins::new(body));
                    origins.prepare(&facts.types, |count| self.charge(count))?;
                    let origin = origins.origin(&facts.types, body, inputs[2])?;
                    calls.push(Instance::new(
                        &facts.types,
                        body.values[origin.0 as usize].ty,
                    )?);
                }
                Some(Kind::Function { .. }) => {}
                _ => return Err("source selector runtime callback lost its callable type".into()),
            }
        }
        Ok(())
    }
    fn layout_dependencies(
        &mut self,
        report: &crate::resolve::expansion::Report,
        facts: &mut Declarations,
        caller: Option<&Body>,
        layouts: &[crate::body::ir::ValueId],
        calls: &mut Vec<Instance>,
    ) -> Result<(), String> {
        if !layouts.is_empty() {
            let body = caller.ok_or("runtime layout data requires its actual caller")?;
            for call in layouts {
                self.charge(1)?;
                let Rvalue::Call { callee, .. } = body.values[call.0 as usize].kind else {
                    return Err("runtime layout dependency lost its actual Call".into());
                };
                let raw = Instance::new(&facts.types, body.values[callee.0 as usize].ty)?;
                let target = body.callable_target(raw);
                let plan = crate::sema::compiler_items::prepare_runtime_layout(
                    report,
                    facts,
                    target,
                    body.source,
                )?;
                if let Some(assertion) = plan.assertion {
                    calls.push(assertion.panic.instance);
                }
            }
        }
        Ok(())
    }
    fn prepared(
        &mut self,
        report: &crate::resolve::expansion::Report,
        facts: &mut Declarations,
        caller: Option<&Body>,
        mut result: Discovered,
    ) -> Result<Demands, String> {
        let mut concrete = Vec::new();
        let mut object_types = Vec::new();
        self.layout_dependencies(report, facts, caller, &result.layouts, &mut result.calls)?;
        if !result.selectors.is_empty() {
            let body = caller.ok_or("source selector requires its actual caller body")?;
            self.selector_origins(facts, body, &result.selectors, &mut result.calls)?;
        }
        for instance in result.calls {
            // Actual evaluated origins remain in their caller namespace until
            // this single crossing into the proved executable target map.
            let instance = caller.map_or(instance, |body| body.callable_target(instance));
            if let Some(element) =
                crate::sema::compiler_items::source_async_drop_glue(report, facts, instance)
                    .map_err(|error| error.to_string())?
            {
                Self::async_drop_dependencies(facts, element, &mut concrete, &mut object_types)?;
            }
            if let Some(selection) = crate::sema::compiler_items::source_drop_glue(facts, instance)?
            {
                object_types.push(selection.element);
            }
            if matches!(facts.types.kind(instance.ty()), Some(Kind::FunctionItem { item, .. })
                if facts.intrinsics.identify(crate::resolve::model::DefId(item.0)).is_some())
            {
                continue;
            }
            if !crate::sema::vtable_plans::prepare_call(report, facts, instance)? {
                concrete.push(instance);
            }
        }
        for (concrete, entries) in result.captured {
            for entry in entries.into_iter().flatten() {
                if entry.adapter().is_some() {
                    result.adapters.push(entry);
                } else {
                    result.closures.push(entry.instance().ty());
                }
            }
            crate::sema::vtable_plans::prepare_captured(
                facts,
                concrete,
                entries.map(|entry| entry.map(crate::body::invocation_entries::Entry::target)),
            )?;
        }
        for (receiver, kind, signature) in result.operators {
            crate::sema::vtable_plans::prepare_operator(report, facts, receiver, kind, signature)?;
        }
        for (source, target) in result.tables {
            crate::sema::vtable_plans::prepare_table(report, facts, source, target)?;
        }
        for (source, target) in result.upcasts {
            crate::sema::vtable_plans::prepare_upcast(report, facts, source, target)?;
        }
        Discovered::collect_tables(
            report,
            facts,
            &mut concrete,
            &mut object_types,
            &mut result.reified,
            &mut result.closures,
            &mut result.invocation_locations,
        )?;
        self.prepare_reified(report, facts, result.reified)?;
        if result.invocation_locations != 0 {
            let mut values = crate::sema::values::Evaluator::new(report, facts);
            for kind in crate::support::call_traits::CallTrait::ALL {
                if result.invocation_locations & (1 << kind as u8) != 0 {
                    self.charge(1)?;
                    values
                        .prepare_invocation_location(kind)
                        .map_err(crate::sema::values::Failure::message)?;
                }
            }
        }
        Ok(Demands {
            adapters: result.adapters,
            closures: result.closures,
            calls: concrete,
            object_types,
            futures: result.futures,
        })
    }
    fn async_drop_dependencies(
        facts: &mut Declarations,
        target: TypeId,
        calls: &mut Vec<Instance>,
        objects: &mut Vec<TypeId>,
    ) -> Result<(), String> {
        use crate::sema::compiler_items::{
            AsyncCleanupMethod, AsyncCleanupRecipe, compiler_cleanup_plan,
        };
        let plan = compiler_cleanup_plan(facts, target).map_err(|error| error.to_string())?;
        let (root, recipes) = plan.parts();
        if root != target {
            return Err("async cleanup dependency changed its actual dropee".into());
        }
        objects.push(root);
        for (ty, recipe) in recipes {
            match recipe {
                AsyncCleanupRecipe::Empty => {}
                AsyncCleanupRecipe::Synchronous(ty) => objects.push(*ty),
                AsyncCleanupRecipe::Product {
                    fields,
                    method,
                    release_box,
                } => {
                    // Authored async constructors must be discovered at their
                    // actual generated call, which proves the opened receiver.
                    if let Some(AsyncCleanupMethod::Synchronous(instance)) = method {
                        calls.push(*instance);
                    }
                    calls.extend(*release_box);
                    objects.push(*ty);
                    objects.extend(fields.iter().map(|&(_, field)| field));
                }
                AsyncCleanupRecipe::Variants { method, cases } => {
                    if let Some(AsyncCleanupMethod::Synchronous(instance)) = method {
                        calls.push(*instance);
                    }
                    objects.push(*ty);
                    for case in cases {
                        objects.extend(case.fields.iter().map(|&(_, field)| field));
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn prepare_reified(
        &mut self,
        report: &crate::resolve::expansion::Report,
        facts: &mut Declarations,
        instances: Vec<Instance>,
    ) -> Result<(), &'static str> {
        if instances.is_empty() {
            return Ok(());
        }
        self.charge(instances.len())?;
        let mut values = crate::sema::values::Evaluator::new(report, facts);
        for instance in instances {
            match values.facts().types.kind(instance.ty()) {
                Some(Kind::FunctionItem { item, .. }) => values
                    .prepare_reified_location(crate::resolve::model::DefId(item.0))
                    .map_err(crate::sema::values::Failure::message)?,
                // A typed constant can hold a noncapturing closure's address.
                // Its checked closure entry owns the ABI and has no caller attribute.
                Some(Kind::Closure { .. }) => {}
                _ => return Err("reification dependency lost its selected callable"),
            }
        }
        Ok(())
    }
    /// One collector follows the dependencies of every body a session
    /// demands, so its work limit is a coarse whole-graph runaway guard.
    fn charge(&mut self, count: usize) -> Result<(), &'static str> {
        self.steps = self.steps.saturating_add(count);
        if self.steps > 1 << 30 {
            return Err("callable dependency work exceeds its whole-graph runaway limit");
        }
        Ok(())
    }
    /// An evaluated inline constant's value is followed like a named one: a
    /// function pointer it holds, such as the partition instance core's
    /// `inst_partition::<T, F>()` selects, is a demanded instance.
    fn inline_values(
        &mut self,
        reader: Reader<'_>,
        body: &Body,
        work: &mut Vec<Work>,
    ) -> Result<(), &'static str> {
        for statement in &body.statements {
            let crate::body::ir::Action::Evaluate(id) = statement.action else {
                continue;
            };
            self.charge(1)?;
            let value = body
                .values
                .get(id.0 as usize)
                .ok_or("invalid evaluated constant value")?;
            let constant = match value.kind {
                Rvalue::InlineConstant(source) => reader
                    .inline(source)
                    .ok_or("missing completed inline constant")?,
                Rvalue::InlineInstance(instance) => reader
                    .inline_instance(instance, value.ty)
                    .ok_or("missing completed anonymous instance")?,
                _ => continue,
            };
            work.push(Work::Value(value.ty, constant));
        }
        Ok(())
    }
    fn run(
        &mut self,
        report: &crate::resolve::expansion::Report,
        facts: &mut Declarations,
        layouts: &mut Layouts,
        body: &Body,
    ) -> Result<Discovered, &'static str> {
        let mut result = Discovered::default();
        let mut work = Vec::new();
        self.charge(body.values.len())?;
        for (index, value) in body.values.iter().enumerate() {
            prepare_value_metadata(facts, value.ty)?;
            if let Rvalue::Unsize { conversion, .. } = value.kind {
                result.conversion(facts, body, index, conversion)?;
            }
            if let Rvalue::Invoke {
                kind,
                signature,
                arguments,
            } = value.kind
            {
                let id = crate::body::ir::ValueId(
                    u32::try_from(index).map_err(|_| "too many callable values")?,
                );
                self.invocation(facts, body, id, (kind, signature, arguments), &mut result)?;
            }
            let operand = match value.kind {
                Rvalue::Reify(id)
                | Rvalue::Cast {
                    kind: Cast::FunctionPointer,
                    operand: id,
                    ..
                }
                | Rvalue::Call { callee: id, .. } => Some(id),
                _ => None,
            };
            if let Some(id) = operand {
                let ty = body
                    .values
                    .get(id.0 as usize)
                    .ok_or("invalid callable operand")?
                    .ty;
                result.callable_operand(report, facts, body, index, value, ty)?;
            }
        }
        let reader = Reader::new(facts);
        for (id, static_) in body::constants::references(body) {
            self.charge(1)?;
            if static_
                && facts
                    .foreign
                    .as_deref()
                    .is_some_and(|r| r.imports_global(id))
            {
                continue;
            }
            let value = reader
                .definition(id)
                .ok_or("missing completed callable constant")?;
            let ty = facts
                .definitions
                .get(id.0 as usize)
                .copied()
                .flatten()
                .ok_or("missing callable constant type")?;
            work.push(Work::Value(ty, value));
        }
        for value in &body.values {
            if let Rvalue::SourceAssociated(source) = value.kind {
                self.charge(1)?;
                let (_, constant) = reader.source_associated(source)?;
                work.push(Work::Value(value.ty, constant));
            }
            if let Rvalue::AssociatedConstant(instance) = value.kind {
                self.charge(1)?;
                work.push(Work::Value(
                    value.ty,
                    reader
                        .associated(instance)
                        .ok_or("missing completed associated constant")?,
                ));
            }
        }
        if let Some(promotions) = &body.promotions {
            for (id, value) in promotions.entries() {
                self.charge(1)?;
                let ty = body
                    .values
                    .get(id.0 as usize)
                    .ok_or("invalid promoted callable value")?
                    .ty;
                work.push(Work::Value(ty, value));
            }
        }
        self.inline_values(reader, body, &mut work)?;
        self.follow(facts, layouts, work, &mut result)?;
        Ok(result)
    }
    fn invocation(
        &mut self,
        facts: &Declarations,
        body: &Body,
        id: crate::body::ir::ValueId,
        invocation: (
            crate::support::call_traits::CallTrait,
            TypeId,
            crate::body::ir::ValueList,
        ),
        result: &mut Discovered,
    ) -> Result<(), &'static str> {
        let entries = body.closure_calls.as_deref();
        if let Some(entry) = entries.and_then(|entries| entries.get(id))
            && entry.adapter().is_some()
        {
            result.adapters.push(entry);
            return Ok(());
        }
        if let Some(member) = entries.and_then(|entries| entries.member(id)) {
            result.calls.push(member.instance());
            return Ok(());
        }
        let (kind, signature, arguments) = invocation;
        let receiver = *body
            .arguments(arguments)
            .first()
            .ok_or("missing call operator receiver")?;
        let receiver = body.values[receiver.0 as usize].ty;
        let mut ty = facts.types.storage_head(receiver)?;
        while let Some(Kind::Reference { referent, .. }) = facts.types.kind(ty) {
            self.charge(1)?;
            ty = facts.types.storage_head(referent)?;
        }
        if matches!(facts.types.kind(ty), Some(Kind::Dynamic { .. })) {
            result.operators.push((receiver, kind, signature));
            return Ok(());
        }
        if matches!(facts.types.kind(ty), Some(Kind::FunctionItem { .. })) {
            let raw = Instance::new(&facts.types, ty)?;
            let target = body.callable_target(raw);
            let Some(Kind::FunctionItem { item, .. }) = facts.types.kind(target.ty()) else {
                return Err("invocation lost its actual function item");
            };
            if facts.recorded_caller_tracking(crate::resolve::model::DefId(item.0))? {
                let kind =
                    crate::body::invocation_entries::item_trait(&facts.types, receiver, kind)?;
                result.invocation_locations |= 1 << kind as u8;
            }
        }
        result.callable(&facts.types, ty, None)
    }
    fn image_dependencies(
        &mut self,
        reader: Reader<'_>,
        ty: TypeId,
        value: Constant,
        work: &mut Vec<Work>,
        result: &mut Discovered,
    ) -> Result<(), &'static str> {
        reader.require_publishable_array(value)?;
        let image = reader.image(value)?;
        if image.ty != ty {
            return Err("constant union image differs from dependency storage");
        }
        self.charge(image.fragments.len())?;
        for fragment in image.complete_words()? {
            match fragment.target {
                crate::sema::values::WordTarget::Value(value) => match reader.view(value)? {
                    View::Reference(id) => work.push(Work::Location(id)),
                    View::Function(instance) => {
                        result.calls.push(instance);
                        result.reified.push(instance);
                    }
                    _ => return Err("constant image has an invalid dependency word"),
                },
                crate::sema::values::WordTarget::Vtable { concrete, target } => {
                    result.tables.push((concrete, target));
                }
            }
        }
        Ok(())
    }
    fn follow(
        &mut self,
        facts: &Declarations,
        layouts: &mut Layouts,
        mut work: Vec<Work>,
        result: &mut Discovered,
    ) -> Result<(), &'static str> {
        let reader = Reader::new(facts);
        while let Some(next) = work.pop() {
            self.charge(1)?;
            match next {
                Work::Location(id) => {
                    if !self.locations.insert(id) {
                        continue;
                    }
                    let location = reader.location(id)?;
                    match location.origin {
                        Origin::Projection { base, .. }
                        | Origin::Subsequence { base, .. }
                        | Origin::ByteOffset { base, .. } => {
                            work.push(Work::Location(base));
                        }
                        Origin::Allocation => work.push(Work::Value(
                            location.ty,
                            location.value.ok_or("missing allocation value")?,
                        )),
                        Origin::Static(id) => {
                            if !facts
                                .foreign
                                .as_deref()
                                .is_some_and(|r| r.imports_global(id))
                            {
                                work.push(Work::Value(
                                    location.ty,
                                    reader.definition(id).ok_or("missing static value")?,
                                ));
                            }
                        }
                    }
                }
                Work::Value(ty, value) => {
                    if !self.values.insert((ty, value)) {
                        continue;
                    }
                    if let Some(crate::sema::values::Metadata::Object { concrete, target }) =
                        value.metadata()
                    {
                        result.tables.push((concrete, target));
                    }
                    let layout = layouts
                        .demand(&facts.types, &facts.aggregates, ty)
                        .map_err(|e| e.message)?;
                    if layouts.at(layout).ok_or("missing constant layout")?.size == 0 {
                        continue;
                    }
                    match reader.view(value)? {
                        View::Function(instance) => {
                            result.calls.push(instance);
                            result.reified.push(instance);
                        }
                        View::Image { .. } => {
                            self.image_dependencies(reader, ty, value, &mut work, result)?;
                        }
                        View::Reference(id) => work.push(Work::Location(id)),
                        View::Repeat { value, length } if length != 0 => {
                            let Some(Kind::Array { element, .. }) = facts.types.kind(ty) else {
                                return Err("repeated constant is not an array");
                            };
                            work.push(Work::Value(element, value));
                        }
                        View::Product { length, variant } => {
                            self.charge(
                                usize::try_from(length)
                                    .map_err(|_| "constant product exceeds host size")?,
                            )?;
                            for index in (0..length).rev() {
                                let child = field(facts, ty, variant, index)?;
                                work.push(Work::Value(child, reader.field(value, index)?));
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        Ok(())
    }
}
fn field(
    facts: &Declarations,
    ty: TypeId,
    variant: Option<crate::sema::members::VariantId>,
    index: u64,
) -> Result<TypeId, &'static str> {
    let index = usize::try_from(index).map_err(|_| "constant field exceeds host size")?;
    // A closure value, such as an inline constant's `move || x`, is the
    // product of its captures, stored as its environment.
    let ty = match facts.types.kind(ty) {
        Some(Kind::Closure { environment, .. }) => environment,
        _ => ty,
    };
    match facts.types.kind(ty) {
        Some(Kind::Array { element, .. }) => Ok(element),
        Some(Kind::Tuple(list)) => facts
            .types
            .list(list)
            .and_then(|l| l.get(index))
            .copied()
            .ok_or("invalid tuple constant field"),
        Some(Kind::Adt(item, _)) => {
            let ordinal = if let Some(id) = variant {
                let variant = facts
                    .members
                    .variants
                    .get(id.0 as usize)
                    .ok_or("invalid constant variant")?;
                if variant.owner != item {
                    return Err("constant variant belongs to another type");
                }
                variant.ordinal as usize
            } else {
                0
            };
            facts
                .aggregates
                .shape(&facts.types, ty)?
                .variant(ordinal)
                .and_then(|variant| facts.types.list(variant.fields))
                .and_then(|l| l.get(index))
                .copied()
                .ok_or("invalid nominal constant field")
        }
        _ => Err("constant product has no field types"),
    }
}

#[cfg(test)]
#[path = "../../../tests/invariants/ub_dependencies.rs"]
mod ub_tests;

#[cfg(test)]
#[path = "../../../tests/invariants/abort_dependencies.rs"]
mod abort_tests;

#[cfg(test)]
#[path = "../../../tests/invariants/transmute_dependencies.rs"]
mod transmute_tests;
