use super::{
    Checker, DeclarationReader, DefId, ExportTraits, Exports, Graph, ImportWork, Result, Shape,
    Site, TypeEncoder, TypeId, TypedCrate, WireResult, Writer, store, terms,
};
use crate::names::metadata::{ImplHead, ImplRow, MetadataCapabilities};
use store::Primitive;
use terms::Term;

pub(super) fn impl_head<T: Copy>(shape: Shape<T>) -> Option<ImplHead> {
    Some(match shape {
        Shape::Parameter(..) => ImplHead::Blanket,
        Shape::Aggregate(def, ..) => ImplHead::Nominal(def),
        Shape::Primitive(primitive) => ImplHead::Primitive(
            u8::try_from(
                Primitive::ALL
                    .iter()
                    .position(|&found| primitive == found)?,
            )
            .ok()?,
        ),
        Shape::Never => ImplHead::Never,
        Shape::Reference(mutable, ..) => ImplHead::Reference(mutable),
        Shape::Pointer(mutable, ..) => ImplHead::Pointer(mutable),
        Shape::Array(..) | Shape::DependentArray(..) => ImplHead::Array,
        Shape::Slice(..) => ImplHead::Slice,
        Shape::Tuple(..) => ImplHead::Tuple,
        Shape::Function { .. } | Shape::Item(..) | Shape::Closure(..) => ImplHead::Callable,
        Shape::Object(..) => ImplHead::Object,
        _ => return None,
    })
}

impl TypedCrate {
    pub(super) fn write_implementations(
        &self,
        graph: &Graph,
        traits: &ExportTraits,
        capabilities: MetadataCapabilities,
        exports: &mut Exports,
        encoder: &mut TypeEncoder,
        out: &mut Writer,
    ) -> WireResult<()> {
        if capabilities.indexed {
            return self.write_impl_buckets(graph, traits, exports, encoder, out);
        }
        out.count(traits.implementations.len())?;
        for &index in &traits.implementations {
            let implementation = self.traits.implementations[index as usize];
            let owner = implementation.owner;
            let goal = implementation.application;
            let head = impl_head(self.types.get(goal.subject)).unwrap_or(ImplHead::Blanket);
            let results = traits
                .result_definitions
                .get(&owner)
                .map_or(&[][..], Vec::as_slice);
            let opaques = traits
                .opaque_overrides
                .get(&owner)
                .map_or(&[][..], Vec::as_slice);
            out.row(|row| {
                exports.reference(graph, goal.definition).write(row);
                head.try_map(|def| Ok(exports.reference(graph, def)))?
                    .write(row);
                let owner = exports.reference(graph, owner);
                debug_assert_eq!(owner.krate, 0);
                row.word(owner.ordinal);
                self.write_trait_impl(graph, (index, results, opaques), exports, encoder, row)
            })?;
        }
        Ok(())
    }
    fn write_impl_buckets(
        &self,
        graph: &Graph,
        traits: &ExportTraits,
        exports: &mut Exports,
        encoder: &mut TypeEncoder,
        out: &mut Writer,
    ) -> WireResult<()> {
        let mut keys = Vec::with_capacity(traits.implementations.len());
        for &index in &traits.implementations {
            let implementation = self.traits.implementations[index as usize];
            let goal = implementation.application;
            let definition = exports.reference(graph, goal.definition);
            let head = impl_head(self.types.get(goal.subject))
                .unwrap_or(ImplHead::Blanket)
                .try_map(|def| Ok(exports.reference(graph, def)))?;
            let owner = exports.reference(graph, implementation.owner);
            debug_assert_eq!(owner.krate, 0);
            keys.push(((definition, head), owner.ordinal, index));
        }
        keys.sort_unstable();
        let start = out.0.len();
        out.word(0);
        let mut count = 0u32;
        let mut payload = Writer::default();
        for bucket in keys.chunk_by(|a, b| a.0 == b.0) {
            count += 1;
            out.row(|row| {
                let (definition, head) = bucket[0].0;
                definition.write(row);
                head.write(row);
                row.compact_count(bucket.len())?;
                let mut last = 0;
                for &(_, ordinal, index) in bucket {
                    let owner = self.traits.implementations[index as usize].owner;
                    let results = traits
                        .result_definitions
                        .get(&owner)
                        .map_or(&[][..], Vec::as_slice);
                    let opaques = traits
                        .opaque_overrides
                        .get(&owner)
                        .map_or(&[][..], Vec::as_slice);
                    row.compact_word(ordinal - last);
                    last = ordinal;
                    payload.0.clear();
                    self.write_trait_impl(
                        graph,
                        (index, results, opaques),
                        exports,
                        encoder,
                        &mut payload,
                    )?;
                    row.compact_count(payload.0.len())?;
                    row.0.extend_from_slice(&payload.0);
                }
                Ok(())
            })?;
        }
        out.0[start..start + 4].copy_from_slice(&count.to_le_bytes());
        Ok(())
    }
}

impl<'g> Checker<'g> {
    pub(in crate::names::types) fn has_imported_nominal_impl(
        &self,
        definition: DefId,
        head: DefId,
    ) -> bool {
        self.metadata_work.as_ref().is_some_and(|work| {
            work.impl_candidates(definition, Some(ImplHead::Nominal(head)))
                .into_iter()
                .flatten()
                .any(|row| work.is_linked(row.krate as usize))
        })
    }

    pub(in crate::names::types) fn has_pending_impl_buckets(&self, definition: DefId) -> bool {
        self.metadata_work.as_ref().is_some_and(|work| {
            !work.loaded_buckets.contains(&(definition, None))
                && work.impl_candidates(definition, None)[0]
                    .iter()
                    .any(|row| work.is_linked(row.krate as usize))
        })
    }

    pub(in crate::names::types) fn demand_imported_impl_peers(
        &mut self,
        source: Site,
        definition: DefId,
        subject: TypeId,
    ) -> Result<()> {
        // Coherence compares preceding headers. Load peers before assigning
        // the local index, including all heads for a blanket Self type.
        let head =
            impl_head(self.typed.types.get(subject)).filter(|&head| head != ImplHead::Blanket);
        let head = if self
            .graph
            .comparison
            .as_ref()
            .and_then(|header| header.trait_kind(definition))
            .is_some()
            || self.graph.iteration_trait(definition).is_some()
        {
            None
        } else {
            head
        };
        self.demand_imported_impls(source, definition, head)
    }

    pub(in crate::names::types) fn demand_impls_for_subject(
        &mut self,
        source: Site,
        definition: DefId,
        subject: TypeId,
    ) -> Result<()> {
        if self.metadata_work.is_none() {
            return Ok(());
        }
        let head = impl_head(self.typed.types.get(subject));
        self.demand_imported_impls(source, definition, head)
    }

    pub(in crate::names::types) fn demand_impls_for_shape(
        &mut self,
        source: Site,
        definition: DefId,
        shape: Option<Shape<Term>>,
    ) -> Result<()> {
        self.demand_imported_impls(source, definition, shape.and_then(impl_head))
    }

    pub(in crate::names::types) fn demand_imported_impls(
        &mut self,
        source: Site,
        definition: DefId,
        head: Option<ImplHead>,
    ) -> Result<()> {
        let Some(work) = self.metadata_work.as_ref() else {
            return Ok(());
        };
        if work.implementations().is_empty()
            || work.loaded_buckets.contains(&(definition, None))
            || work.loaded_buckets.contains(&(definition, head))
        {
            return Ok(());
        }
        let first = self.typed.traits.implementations.len();
        self.with_metadata_templates(source, |checker, work| {
            let candidates = work.impl_candidates(definition, head);
            checker.load_impl_groups(work, candidates, source, definition)?;
            work.loaded_buckets.insert((definition, head));
            Ok(())
        })?;
        self.check_imported_specializations(first, source)
    }

    pub(super) fn verify_imported_impls(&mut self, source: Site) -> Result<()> {
        let first = self.typed.traits.implementations.len();
        self.with_metadata_templates(source, |checker, work| {
            for group in work
                .implementations()
                .chunk_by(|a, b| a.definition == b.definition)
            {
                let definition = group[0].definition;
                if work.loaded_buckets.contains(&(definition, None)) {
                    continue;
                }
                checker.load_impl_groups(work, [group, &[]], source, definition)?;
                work.loaded_buckets.insert((definition, None));
            }
            Ok(())
        })?;
        self.check_imported_specializations(first, source)
    }

    fn check_imported_specializations(&mut self, first: usize, source: Site) -> Result<()> {
        if self.typed.traits.specialization.is_some() {
            // Projected edges can demand implementations from other
            // buckets. Restore the loader before proving those equations.
            self.validate_imported_specializations(first, source)
                .map_err(|message| self.error(source, message))?;
        }
        Ok(())
    }

    fn load_impl_groups(
        &mut self,
        work: &mut ImportWork<'g>,
        candidates: [&'g [ImplRow]; 2],
        source: Site,
        definition: DefId,
    ) -> WireResult<()> {
        let groups = candidates
            .into_iter()
            .flat_map(|rows| rows.chunk_by(|a, b| a.head == b.head));
        if !groups.clone().any(|group| {
            !work
                .loaded_buckets
                .contains(&(definition, Some(group[0].head)))
        }) {
            return Ok(());
        }
        // Materialize the trait and its inventory before registering any impl.
        work.demand(definition);
        self.finish_imports(work)?;
        let members = work.impl_members.remove(&definition).unwrap_or_default();
        self.typed.types.publication_revision += 1;
        for group in groups {
            if !work
                .loaded_buckets
                .insert((definition, Some(group[0].head)))
            {
                continue;
            }
            for row in group {
                let krate = row.krate as usize;
                if !work.is_linked(krate) {
                    continue;
                }
                let mut input = DeclarationReader {
                    row: work.artifact(krate).row(&row.bytes),
                    work,
                    krate,
                    source,
                    graph: self.graph,
                    const_arguments: None,
                };
                self.read_trait_impl(row, &members, &mut input)?;
                input.row.finish()?;
            }
        }
        if members.methods != 0 || !members.results.is_empty() || members.constants != 0 {
            work.impl_members.insert(definition, members);
        }
        self.finish_imports(work)
    }
}
