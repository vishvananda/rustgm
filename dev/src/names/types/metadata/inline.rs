use crate::names::types::FactResult;
use crate::source::output_index;
use std::sync::Arc;

use super::{
    Checker, DeclarationReader, DefId, Exports, Graph, HashMap, ImportWork, MetadataWriter, Result,
    Shape, Site, TypeEncoder, TypeId, TypedCrate, ValueGraph, WireResult, Writer, constants, ir,
    site_key,
};
use crate::names::metadata::{BodyFlavor, INLINE_PROMOTION, INLINE_ROOT, InlineId};

const REPEATED_PAYLOAD: u8 = 1 << 7;

#[derive(Clone, Copy)]
pub(in crate::names::types) struct InlineEntry {
    pub(in crate::names::types) source: Site,
    pub(in crate::names::types) owner: DefId,
    pub(in crate::names::types) facts: u32,
    pub(in crate::names::types) ty: TypeId,
    repeat: Option<TypeId>,
    parent: u32,
}

impl InlineEntry {
    pub(in crate::names::types) fn is_promotion(self) -> bool {
        self.parent == INLINE_PROMOTION
    }
}

#[derive(Default)]
pub(in crate::names::types) struct InlinePublication {
    entries: Vec<InlineEntry>,
    ordinals: HashMap<Site, u32>,
    promotions: Option<Box<PromotionEntries>>,
}

struct PromotionEntries {
    first: usize,
    operands: Vec<Site>,
    ordinals: HashMap<Site, u32>,
}

impl InlinePublication {
    pub(super) fn collect(typed: &TypedCrate, exports: &Exports) -> FactResult<Self> {
        let Some(sources) = &typed.inline_constants else {
            return Ok(Self::default());
        };
        let mut roots = HashMap::<Site, Vec<Site>>::default();
        let mut children = HashMap::<Site, Vec<Site>>::default();
        let mut ordered: Vec<_> = sources.keys().copied().collect();
        ordered.sort_unstable_by_key(|&site| site_key(site));
        for source in ordered {
            let entry = sources[&source];
            if entry.parent != source
                && sources
                    .get(&entry.parent)
                    .is_some_and(|parent| parent.owner == entry.owner)
            {
                children.entry(entry.parent).or_default().push(source);
            } else {
                roots.entry(entry.owner).or_default().push(source);
            }
        }
        let mut result = Self::default();
        let mut pending = Vec::new();
        for &def in &exports.definitions {
            let owner = typed
                .function_body(def)
                .map(|f| (f.body, f.facts))
                .or_else(|| {
                    let index = typed
                        .initializers
                        .binary_search_by_key(&def, |init| init.def)
                        .ok()?;
                    let init = typed.initializers[index];
                    Some((init.value, init.facts))
                });
            let Some((owner, facts)) = owner else {
                continue;
            };
            let Some(sites) = roots.remove(&owner) else {
                continue;
            };
            pending.extend(sites.into_iter().rev().map(|site| (site, INLINE_ROOT)));
            while let Some((source, parent)) = pending.pop() {
                let ordinal = output_index(result.entries.len())?;
                let ty = typed.exported_type(source)?;
                result.entries.push(InlineEntry {
                    source,
                    owner: def,
                    facts,
                    ty,
                    repeat: sources[&source].repeat_type(typed, source),
                    parent,
                });
                result.ordinals.insert(source, ordinal);
                if let Some(sites) = children.remove(&source) {
                    pending.extend(sites.into_iter().rev().map(|site| (site, ordinal)));
                }
            }
        }
        Ok(result)
    }

    pub(in crate::names::types) fn ordinal(&self, site: Site) -> WireResult<u32> {
        self.ordinals
            .get(&site)
            .copied()
            .ok_or("metadata inline constant has no lexical owner")
    }

    pub(in crate::names::types) fn entries(&self) -> &[InlineEntry] {
        &self.entries
    }

    pub(super) fn add_promotions(
        &mut self,
        typed: &TypedCrate,
        bodies: &HashMap<DefId, BodyFlavor>,
    ) -> FactResult<()> {
        let Some(records) = typed.metadata_promotions.get() else {
            return Ok(());
        };
        let mut promotions = PromotionEntries {
            first: self.entries.len(),
            operands: Vec::new(),
            ordinals: HashMap::default(),
        };
        for &record in records {
            if !bodies
                .get(&record.owner)
                .is_some_and(|flavor| flavor.has_code() && !flavor.initializer())
            {
                continue;
            }
            let std::collections::hash_map::Entry::Vacant(entry) =
                promotions.ordinals.entry(record.operand)
            else {
                continue;
            };
            let ty = typed.exported_type(record.base)?;
            entry.insert(output_index(self.entries.len())?);
            promotions.operands.push(record.operand);
            self.entries.push(InlineEntry {
                source: record.base,
                owner: record.owner,
                facts: record.facts,
                ty,
                repeat: None,
                parent: INLINE_PROMOTION,
            });
        }
        if !promotions.operands.is_empty() {
            self.promotions = Some(Box::new(promotions));
        }
        Ok(())
    }

    pub(in crate::names::types) fn promotion(&self, operand: Site) -> WireResult<u32> {
        self.promotions
            .as_ref()
            .and_then(|data| data.ordinals.get(&operand).copied())
            .ok_or("metadata promotion has no checked backing expression")
    }

    fn promotion_operand(&self, ordinal: usize) -> Option<Site> {
        let data = self.promotions.as_ref()?;
        data.operands.get(ordinal.checked_sub(data.first)?).copied()
    }
}

impl MetadataWriter<'_> {
    pub(in crate::names::types) fn inline_entries(&self) -> &[InlineEntry] {
        self.plan.inline.entries()
    }

    pub(in crate::names::types) fn capture_inline(
        &mut self,
        graph: &Graph,
        typed: &TypedCrate,
        ordinal: usize,
        write: impl FnOnce(
            &mut TypeEncoder,
            &mut Exports,
            &InlinePublication,
            &mut Writer,
        ) -> WireResult<()>,
    ) {
        if self.failure.is_some() {
            return;
        }
        let entry = self.plan.inline.entries[ordinal];
        let owner = self.plan.exports.reference(graph, entry.owner);
        debug_assert_eq!(owner.krate, 0);
        self.failure = self
            .inline_rows
            .row(|row| {
                row.word(owner.ordinal);
                row.word(entry.parent);
                row.word(self.types.index(&typed.types, entry.ty));
                let tag = row.0.len();
                row.byte(if entry.repeat.is_some() {
                    REPEATED_PAYLOAD
                } else {
                    0
                });
                if let Some(repeat) = entry.repeat {
                    row.word(self.types.index(&typed.types, repeat));
                }
                let value = typed.data.as_ref().and_then(|data| {
                    if let Some(operand) = self.plan.inline.promotion_operand(ordinal) {
                        data.promoted(entry.owner, operand)
                    } else {
                        data.inline_value(entry.owner, entry.source)
                    }
                });
                if let Some((None, value)) = value {
                    if entry.is_promotion()
                        && matches!(value.value, constants::Value::Unfilled)
                        && matches!(typed.types.get(value.ty), Shape::Array(_, [0, 0]))
                    {
                        row.0[tag] |= 2;
                        return Ok(());
                    }
                    if typed
                        .write_value_graph(value, &mut self.types, row, None)
                        .is_ok()
                    {
                        row.0[tag] |= 1;
                        return Ok(());
                    }
                }
                write(
                    &mut self.types,
                    &mut self.plan.exports,
                    &self.plan.inline,
                    row,
                )
            })
            .and_then(|()| {
                super::check_contract_bytes(
                    graph,
                    &self.bodies,
                    &self.inline_rows,
                    &self.plan.exports,
                )
            })
            .err();
    }
}

pub(in crate::names::types) struct ImportedInline {
    pub(in crate::names::types) owner: DefId,
    pub(in crate::names::types) ty: TypeId,
    pub(in crate::names::types) promotion: bool,
    pub(in crate::names::types) repeat: Option<TypeId>,
    pub(in crate::names::types) payload: InlinePayload,
}

pub(in crate::names::types) enum InlinePayload {
    Body(Box<ir::ImportedBody>),
    Value(ValueGraph),
    EmptyPromotion,
}

impl ImportedInline {
    pub(in crate::names::types) fn shared_promotion(&self) -> bool {
        self.promotion
            && matches!(
                self.payload,
                InlinePayload::Value(_) | InlinePayload::EmptyPromotion
            )
    }

    pub(super) fn verify(
        &self,
        checker: &Checker<'_>,
        source: Site,
        checks: &mut ir::MetadataChecks<'_>,
    ) -> Result<()> {
        match &self.payload {
            InlinePayload::Body(body) => body.verify(checks),
            InlinePayload::EmptyPromotion => Ok(()),
            InlinePayload::Value(graph) => graph
                .materialize(&checker.typed, &mut constants::ProductStorage::default())
                .map(|_| ())
                .map_err(|message| checker.error(source, message)),
        }
    }
}

impl<'g> Checker<'g> {
    pub(in crate::names::types) fn demand_imported_inline(
        &mut self,
        id: InlineId,
        site: Site,
    ) -> Result<()> {
        if self
            .typed
            .imported_inline
            .as_ref()
            .is_some_and(|loaded| loaded.contains_key(&id))
        {
            return Ok(());
        }
        self.with_metadata_templates(site, |checker, work| {
            checker.load_imported_inline(id, site, work)
        })
    }

    fn load_imported_inline(
        &mut self,
        id: InlineId,
        site: Site,
        work: &mut ImportWork<'g>,
    ) -> WireResult<()> {
        let krate = id.krate as usize;
        let (owner, parent, row) = work
            .artifact(krate)
            .inline(id.ordinal)?
            .ok_or("metadata inline index out of bounds")?;
        work.demand(owner);
        let mut reader = DeclarationReader {
            row,
            work,
            krate,
            source: site,
            graph: self.graph,
            const_arguments: None,
        };
        let ty = reader.ty(&mut self.typed)?;
        let promotion = parent == INLINE_PROMOTION;
        let tag = reader.row.byte()?;
        let repeat = if tag & REPEATED_PAYLOAD != 0 {
            let repeat = reader.ty(&mut self.typed)?;
            if promotion
                || !matches!(
                    self.typed.types.get(repeat),
                    Shape::Array(..) | Shape::DependentArray(..)
                )
            {
                return Err("invalid metadata inline repeat type");
            }
            Some(repeat)
        } else {
            None
        };
        let mut payload = match tag & !REPEATED_PAYLOAD {
            0 => InlinePayload::Body(Box::new(ir::ImportedBody::read_inline(
                &mut self.typed,
                owner,
                (if promotion { INLINE_ROOT } else { id.ordinal }, ty),
                &mut reader,
            )?)),
            1 => InlinePayload::Value(ValueGraph::read(ty, &mut reader, &mut self.typed)?),
            2 if promotion && matches!(self.typed.types.get(ty), Shape::Array(_, [0, 0])) => {
                InlinePayload::EmptyPromotion
            }
            _ => return Err("invalid metadata inline payload"),
        };
        reader.row.finish()?;
        self.finish_imports(work)?;
        let storage = match &mut payload {
            InlinePayload::Body(body) => {
                body.resolve_aggregates(&self.typed)?;
                body.storage()
            }
            InlinePayload::Value(graph) => graph.storage(),
            InlinePayload::EmptyPromotion => 0,
        };
        self.typed
            .charge_template_storage(storage + std::mem::size_of::<ImportedInline>())?;
        self.typed
            .imported_inline
            .get_or_insert_with(Box::default)
            .insert(
                id,
                Arc::new(ImportedInline {
                    owner,
                    ty,
                    promotion,
                    repeat,
                    payload,
                }),
            );
        Ok(())
    }
}
