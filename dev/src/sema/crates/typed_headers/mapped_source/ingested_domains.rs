//! Version nine keeps body-owned recipes dormant in the existing typed cursor.
use super::{Context, Declarations, Error, Headers, error};
use crate::{
    resolve::{
        body_origin::ImportedDeclarationId,
        crates::{ReservationWork, unpaid_provided::RecipeView},
    },
    sema::crates::typed_headers::{
        recipe_cursor::{Availability, Cursor, Demand, Maps, MemoReader, Port, Recorded, Reserved},
        unpaid_provided::{
            AnonymousHeader, ClosureHeader, InitializerHeader, OrdinaryDomain, OrdinaryRecords,
            ordinary_requests,
        },
    },
    support::crates::generics::{self as g, source as s},
    types::{RegionId, TypeId, arguments::Argument},
};
use std::{
    cell::{Ref, RefCell},
    rc::Rc,
};
#[path = "ingested_constant_operands.rs"]
mod constant_operands;

pub(super) struct Lazy {
    reader: MemoReader,
    maps: Rc<Maps>,
    writer: RefCell<Writer>,
}
struct Writer {
    cursor: Cursor,
    records: Box<OrdinaryRecords>,
    constants: constant_operands::Operands,
}
impl Lazy {
    #[cfg(test)]
    pub(super) fn observed(&self) -> Result<(usize, usize, usize), Error> {
        let writer = self
            .writer
            .try_borrow()
            .map_err(|_| error("reentrant ordinary test observation"))?;
        let counters = writer.cursor.counters();
        Ok((writer.records.completed(), counters.expanded, counters.hits))
    }
    pub(super) fn prepare_body(
        &self,
        graph: &super::Graph,
        facts: &mut Declarations,
        definition: crate::resolve::model::DefId,
        initializer: Option<InitializerHeader>,
        work: &mut ReservationWork,
    ) -> Result<OrdinaryDomain, Error> {
        graph.require_store(&facts.types).map_err(error)?;
        let view = graph.recipe_view();
        let mut writer = self
            .writer
            .try_borrow_mut()
            .map_err(|_| error("reentrant ordinary original preparation"))?;
        writer
            .cursor
            .require_reader(&self.reader, &view, &facts.types, work)?;
        let domain = if let Some(initializer) = initializer {
            writer
                .records
                .prepare_initializer(&view, facts, initializer, work)?
        } else {
            let header = facts
                .crates
                .as_deref()
                .and_then(|linkage| linkage.originals.as_deref())
                .and_then(|headers| headers.get(definition))
                .ok_or_else(|| error("ordinary original lost its current installed header"))?;
            writer
                .records
                .prepare(&view, facts, definition, header, work)?
        };
        if domain.environment().is_some() {
            return Ok(domain);
        }
        self.prepare_body_operations(graph, facts, &mut writer, &domain, None, work)?;
        Ok(domain)
    }
    pub(super) fn prepare_closure_body(
        &self,
        graph: &super::Graph,
        facts: &mut Declarations,
        closure: ClosureHeader,
        work: &mut ReservationWork,
    ) -> Result<OrdinaryDomain, Error> {
        graph.require_store(&facts.types).map_err(error)?;
        let view = graph.recipe_view();
        let mut writer = self
            .writer
            .try_borrow_mut()
            .map_err(|_| error("reentrant ordinary closure preparation"))?;
        writer
            .cursor
            .require_reader(&self.reader, &view, &facts.types, work)?;
        let domain = writer
            .records
            .prepare_closure(&view, facts, closure, work)?;
        if domain.environment().is_some() {
            return Ok(domain);
        }
        self.prepare_body_operations(graph, facts, &mut writer, &domain, Some(closure), work)?;
        Ok(domain)
    }
    pub(super) fn prepare_anonymous_body(
        &self,
        graph: &super::Graph,
        facts: &mut Declarations,
        anonymous: AnonymousHeader,
        work: &mut ReservationWork,
    ) -> Result<OrdinaryDomain, Error> {
        graph.require_store(&facts.types).map_err(error)?;
        let view = graph.recipe_view();
        let mut writer = self
            .writer
            .try_borrow_mut()
            .map_err(|_| error("reentrant ordinary anonymous preparation"))?;
        writer
            .cursor
            .require_reader(&self.reader, &view, &facts.types, work)?;
        let domain = writer
            .records
            .prepare_anonymous(&view, facts, anonymous, work)?;
        if domain.environment().is_some() {
            return Ok(domain);
        }
        self.prepare_body_operations(graph, facts, &mut writer, &domain, None, work)?;
        Ok(domain)
    }
    fn prepare_body_operations(
        &self,
        graph: &super::Graph,
        facts: &mut Declarations,
        writer: &mut Writer,
        domain: &OrdinaryDomain,
        closure: Option<ClosureHeader>,
        work: &mut ReservationWork,
    ) -> Result<(), Error> {
        let view = graph.recipe_view();
        let raw = domain.raw()?;
        let rows = view.rows()?;
        let original = rows
            .originals
            .get(rows.original_index(raw).map_err(error)?)
            .ok_or_else(|| error("ordinary original lost its current raw body"))?;
        let mut port = Recorded::ordinary(
            Reserved::new(view, &self.maps, &facts.types, work)?.with_opaques(&facts.opaques),
            domain,
            &facts.lifetimes.callables,
        );
        work.charge(
            original
                .locals
                .len()
                .saturating_add(original.values.len().saturating_mul(2))
                .saturating_add(original.projections.len())
                .saturating_add(original.calls.len())
                .saturating_add(1),
        )?;
        let Writer {
            cursor,
            constants,
            records,
        } = writer;
        let operands = operation_types(
            original,
            constants,
            &mut port,
            cursor,
            &mut facts.types,
            work,
        )?;
        for normalization in &rows.body_input(raw).map_err(error)?.normalizations {
            work.charge(1)?;
            if let Some(scoped) = &normalization.scoped {
                for block in &scoped.blocks {
                    work.charge(1)?;
                    for relation in &block.types {
                        require_type(cursor, &mut port, &mut facts.types, relation.ty, work)?;
                    }
                }
            }
        }
        if let Some(closure) = closure {
            self.prepare_closure_formation(
                graph,
                (&mut facts.types, &facts.opaques, &facts.lifetimes.callables),
                closure,
                &mut port,
                (cursor, records),
                work,
            )?;
        }
        let super::Applications::Lazy { memo, reader } = &graph.applications else {
            return Err(error(
                "ordinary original lost its actual lazy application owner",
            ));
        };
        let view = graph.recipe_view();
        let mut applications = memo.writer(reader, &view, &facts.types, work)?;
        ordinary_requests(raw, port, cursor, &mut applications, &mut facts.types, work)?;
        constants.finish(raw, operands, cursor, facts, work)
    }

    fn prepare_closure_formation(
        &self,
        graph: &super::Graph,
        (types, opaques, callables): (
            &mut crate::types::Store,
            &crate::sema::opaque::Opaques,
            &crate::types::callable::Templates,
        ),
        closure: ClosureHeader,
        port: &mut Recorded<'_, '_, '_>,
        (cursor, records): (&mut Cursor, &OrdinaryRecords),
        work: &mut ReservationWork,
    ) -> Result<(), Error> {
        let view = graph.recipe_view();
        let rows = view.rows()?;
        let Some(table) = rows.closures() else {
            return Ok(());
        };
        let Some(formation) = table
            .header(closure.closure_ref)
            .and_then(|header| header.output)
            .and_then(|output| output.formation)
        else {
            return Ok(());
        };
        let inputs = formation
            .inputs
            .slice(&table.formation_inputs)
            .map_err(error)?;
        for input in inputs {
            work.charge(1)?;
            require_type(cursor, port, types, input.child, work)?;
        }
        let parent_domain = records
            .domain_for_raw(&view, closure.parent_raw)?
            .ok_or_else(|| {
                error("ordinary closure formation requires its prepared parent domain")
            })?;
        let mut parent_port = Recorded::ordinary(
            Reserved::new(view, &self.maps, types, work)?.with_opaques(opaques),
            &parent_domain,
            callables,
        );
        for input in inputs {
            work.charge(1)?;
            require_type(cursor, &mut parent_port, types, input.parent, work)?;
        }
        Ok(())
    }

    pub(super) fn closure_body(
        &self,
        graph: &super::Graph,
        facts: &Declarations,
        closure: ClosureHeader,
        work: &mut ReservationWork,
    ) -> Result<(OrdinaryDomain, Option<OrdinaryDomain>), Error> {
        graph.require_store(&facts.types).map_err(error)?;
        let view = graph.recipe_view();
        let writer = self
            .writer
            .try_borrow()
            .map_err(|_| error("reentrant ordinary closure lookup"))?;
        writer
            .cursor
            .require_reader(&self.reader, &view, &facts.types, work)?;
        let domain = writer.records.closure(&view, facts, closure, work)?;
        let parent = writer.records.domain_for_raw(&view, closure.parent_raw)?;
        Ok((domain, parent))
    }

    pub(super) fn anonymous_body(
        &self,
        graph: &super::Graph,
        facts: &Declarations,
        anonymous: AnonymousHeader,
        work: &mut ReservationWork,
    ) -> Result<(OrdinaryDomain, Option<OrdinaryDomain>), Error> {
        graph.require_store(&facts.types).map_err(error)?;
        let view = graph.recipe_view();
        let writer = self
            .writer
            .try_borrow()
            .map_err(|_| error("reentrant ordinary anonymous lookup"))?;
        writer
            .cursor
            .require_reader(&self.reader, &view, &facts.types, work)?;
        let domain = writer.records.anonymous(&view, facts, anonymous, work)?;
        let parent = writer.records.domain_for_raw(&view, anonymous.parent_raw)?;
        Ok((domain, parent))
    }

    pub(super) fn closure_id(
        &self,
        reference: s::ClosureRef,
    ) -> Result<crate::types::closure::ClosureId, &'static str> {
        self.maps.closure(reference.0 as usize)
    }

    pub(super) fn closure_ref(
        &self,
        identity: crate::types::closure::ClosureId,
    ) -> Option<s::ClosureRef> {
        self.maps.closure_ref(identity)
    }

    pub(super) fn body(
        &self,
        graph: &super::Graph,
        facts: &Declarations,
        definition: crate::resolve::model::DefId,
        header: &super::super::Header,
        work: &mut ReservationWork,
    ) -> Result<OrdinaryDomain, Error> {
        graph.require_store(&facts.types).map_err(error)?;
        let view = graph.recipe_view();
        let writer = self
            .writer
            .try_borrow()
            .map_err(|_| error("reentrant ordinary original lookup"))?;
        writer
            .cursor
            .require_reader(&self.reader, &view, &facts.types, work)?;
        writer.records.get(&view, facts, definition, header, work)
    }
    pub(super) fn initializer_body(
        &self,
        graph: &super::Graph,
        facts: &Declarations,
        initializer: InitializerHeader,
        work: &mut ReservationWork,
    ) -> Result<OrdinaryDomain, Error> {
        graph.require_store(&facts.types).map_err(error)?;
        let view = graph.recipe_view();
        let writer = self
            .writer
            .try_borrow()
            .map_err(|_| error("reentrant ordinary initializer lookup"))?;
        writer
            .cursor
            .require_reader(&self.reader, &view, &facts.types, work)?;
        writer.records.initializer(&view, facts, initializer, work)
    }
    pub(super) fn prepare(
        context: &Context<'_>,
        facts: &mut Declarations,
        root: ImportedDeclarationId,
        closures: Vec<crate::types::closure::ClosureId>,
        budget: &mut Headers,
    ) -> Result<Self, Error> {
        let mut work = begin(budget);
        let result = Self::new(context, facts, root, closures, &mut work);
        finish(budget, &work);
        result
    }
    fn new(
        context: &Context<'_>,
        facts: &mut Declarations,
        root: ImportedDeclarationId,
        closures: Vec<crate::types::closure::ClosureId>,
        work: &mut ReservationWork,
    ) -> Result<Self, Error> {
        let rows = context.descriptor.rows();
        let view = RecipeView::retained_parts(
            context.imported.dependencies(),
            context.provider_index,
            context.catalog,
            root,
        );
        work.charge(rows.types.len().saturating_mul(3).saturating_add(1))?;
        work.reserve(
            size_of::<Self>()
                .saturating_add(
                    Cursor::scratch_bytes(rows.types.len()).saturating_sub(size_of::<Cursor>()),
                )
                .saturating_add(Maps::allocation_bound(
                    rows.slots.len(),
                    rows.regions.len(),
                    closures.len(),
                ))
                .saturating_add(
                    facts
                        .types
                        .node_allocation_bound(rows.types.len().saturating_add(rows.slots.len())),
                )
                .saturating_add(facts.types.parameter_allocation_bound(rows.slots.len())),
        )?;
        let mut cursor = Cursor::prepaid(
            rows.types.len(),
            Availability::DeclaredSignatures,
            facts.types.arena_identity(),
            root,
        );
        let maps = Maps::prepaid(&view, &facts.types, closures)?;
        let records = Box::new(OrdinaryRecords::new(&view, work)?);
        let mut port = Reserved::new(view, &maps, &facts.types, work)?.with_opaques(&facts.opaques);
        work.charge(
            rows.slots
                .len()
                .saturating_add(rows.functions.len().saturating_mul(4))
                .saturating_add(rows.traits.len())
                .saturating_add(rows.implementations.len())
                .saturating_add(rows.clauses.len())
                .saturating_add(rows.roots.len())
                .saturating_add(rows.arguments.len()),
        )?;
        for (index, slot) in rows.slots.iter().enumerate() {
            // A declared const slot must exist even if its only use is in
            // an original body and no header type recipe has demanded it.
            // Written nominal and trait lifetimes enter the template. Body
            // lifetimes remain attached to their own region domain.
            if matches!(
                slot.kind,
                s::ParameterKind::Type { .. } | s::ParameterKind::Const { .. }
            ) || super::slot_bindings::template_lifetime(&rows.declarations, slot)
            {
                port.slot(
                    &mut facts.types,
                    s::SlotRef(
                        u32::try_from(index)
                            .map_err(|_| error("ordinary slot ordinal overflow"))?,
                    ),
                    work,
                )?;
            }
        }
        prepare_declared_regions(rows, &mut port, work)?;
        super::ingest_roots::prepare(rows, &mut |root| {
            let ready = match root {
                super::ingest_roots::Root::Type(ty) => matches!(
                    cursor.demand(&mut port, &mut facts.types, ty, work)?,
                    Demand::Ready(_)
                ),
                super::ingest_roots::Root::Region(region) => {
                    matches!(port.region(region, work)?, Demand::Ready(_))
                }
            };
            if ready {
                Ok(())
            } else {
                Err(error(
                    "ordinary header requires its actual declared recipe dependency",
                ))
            }
        })?;
        let reader = cursor.reader(port.recipe_view(), &facts.types, work)?;
        Ok(Self {
            reader,
            maps,
            writer: RefCell::new(Writer {
                cursor,
                records,
                constants: constant_operands::Operands::default(),
            }),
        })
    }
    pub(super) fn ty(&self, reference: g::TypeRef) -> Result<TypeId, Error> {
        self.writer
            .try_borrow()
            .map_err(|_| error("reentrant ordinary type memo lookup"))?
            .cursor
            .child(reference)
    }
    pub(super) fn constant_arguments(
        &self,
        body: crate::support::crates::owner_catalog::BodyRef,
        arguments: g::Range,
    ) -> Result<crate::types::GenericArgs, Error> {
        self.writer
            .try_borrow()
            .map_err(|_| error("reentrant associated constant argument lookup"))?
            .constants
            .arguments(body, arguments)
    }
    pub(super) fn constant_goals(
        &self,
        body: crate::support::crates::owner_catalog::BodyRef,
    ) -> Result<Ref<'_, [crate::types::parameters::predicates::Predicate]>, Error> {
        self.writer
            .try_borrow()
            .map(|writer| Ref::map(writer, |writer| writer.constants.goals(body)))
            .map_err(|_| error("reentrant associated constant goal lookup"))
    }
    pub(super) fn slot(&self, reference: s::SlotRef) -> Result<Argument, Error> {
        self.maps
            .slot(reference.0 as usize)
            .map_err(error)?
            .ok_or_else(|| error("ordinary formal requires its actual pending declaration"))
    }
    pub(super) fn region(&self, reference: s::RegionRef) -> Result<RegionId, Error> {
        self.maps
            .region(reference.0 as usize)
            .map_err(error)?
            .ok_or_else(|| error("ordinary region requires its actual owning body domain"))
    }
}
/// Materialize the actual declaration regions before opening type recipes.
fn prepare_declared_regions(
    rows: s::ValidatedView<'_>,
    port: &mut Reserved<'_, '_>,
    work: &mut ReservationWork,
) -> Result<(), Error> {
    for range in rows
        .functions
        .iter()
        .map(|header| header.regions.bounds)
        .chain(rows.traits.iter().map(|header| header.region_bounds))
        .chain(
            rows.implementations
                .iter()
                .map(|header| header.region_bounds),
        )
        .chain(
            rows.cold()
                .nominal_region_bounds
                .iter()
                .map(|row| row.bounds),
        )
    {
        for bound in range.slice(&rows.region_bounds).map_err(error)? {
            for region in [bound.longer, bound.shorter] {
                if matches!(port.region(region, work)?, Demand::Blocked(_)) {
                    return Err(error(
                        "ordinary header requires its actual declared lifetime",
                    ));
                }
            }
        }
    }
    Ok(())
}
fn operation_types(
    original: &s::Original,
    constants: &mut constant_operands::Operands,
    port: &mut Recorded<'_, '_, '_>,
    cursor: &mut Cursor,
    store: &mut crate::types::Store,
    work: &mut ReservationWork,
) -> Result<constant_operands::Uses, Error> {
    let mut operands = constant_operands::Uses::default();
    for local in &original.locals {
        require_type(cursor, port, store, local.ty, work)?;
    }
    for value in &original.values {
        require_type(cursor, port, store, value.ty, work)?;
        match value.kind {
            s::ValueKind::Call { signature, .. }
            | s::ValueKind::Await { signature, .. }
            | s::ValueKind::PointerCall { signature, .. }
            | s::ValueKind::Invoke { signature, .. } => {
                require_type(cursor, port, store, signature, work)?;
            }
            s::ValueKind::AssociatedConstant {
                declaration,
                arguments,
            } => {
                let operand = constants.prepare(
                    original.body,
                    (declaration, arguments, value.ty),
                    port,
                    cursor,
                    store,
                    work,
                )?;
                operands.push(operand, work)?;
            }
            _ => {}
        }
    }
    for root in original
        .projections
        .iter()
        .map(|projection| projection.ty)
        .chain(original.calls.iter().map(|call| call.signature))
        .chain(std::iter::once(original.result))
    {
        require_type(cursor, port, store, root, work)?;
    }
    Ok(operands)
}
fn require_type(
    cursor: &mut Cursor,
    port: &mut Recorded<'_, '_, '_>,
    store: &mut crate::types::Store,
    root: g::TypeRef,
    work: &mut ReservationWork,
) -> Result<(), Error> {
    if matches!(cursor.demand(port, store, root, work)?, Demand::Blocked(_)) {
        return Err(error(
            "ordinary original requires its actual typed recipe dependency",
        ));
    }
    Ok(())
}
pub(super) fn begin(budget: &Headers) -> ReservationWork {
    ReservationWork {
        steps: budget.work.get(),
        retained: budget.base.saturating_add(budget.bytes),
        peak: 0,
    }
}
pub(super) fn finish(budget: &mut Headers, work: &ReservationWork) {
    budget.work.set(budget.work.get().max(work.steps));
    budget.bytes = budget.bytes.max(work.retained.saturating_sub(budget.base));
}
