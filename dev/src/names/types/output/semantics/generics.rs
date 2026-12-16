use super::{
    DefinitionOrder, Predicate, RegionFact, Shape, TypedCrate, Write, capability_name, io,
};
use crate::names::types::regions::scoped_proofs::{
    ConditionLayout, EffectPosition, Layout, Position, ScopedProofs, Step,
};

#[derive(Default)]
pub(super) struct Counts {
    quantifiers: usize,
    families: usize,
    family_bounds: usize,
    family_regions: usize,
    opaques: usize,
    opaque_bounds: usize,
    hidden_types: usize,
    opaque_body_results: usize,
    opaque_implementations: usize,
    proofs: usize,
    proof_scopes: usize,
    proof_blocks: usize,
    proof_sources: usize,
    proof_owned: usize,
    proof_relations: usize,
    proof_types: usize,
}

impl Counts {
    pub(super) fn write(self, out: &mut impl Write) -> io::Result<()> {
        write!(
            out,
            " quantifiers={} families={} family-bounds={} family-regions={} opaques={} opaque-bounds={} hidden-types={} opaque-body-results={} opaque-implementations={} proofs={} proof-scopes={} proof-blocks={} proof-sources={} proof-owned={} proof-relations={} proof-types={}",
            self.quantifiers,
            self.families,
            self.family_bounds,
            self.family_regions,
            self.opaques,
            self.opaque_bounds,
            self.hidden_types,
            self.opaque_body_results,
            self.opaque_implementations,
            self.proofs,
            self.proof_scopes,
            self.proof_blocks,
            self.proof_sources,
            self.proof_owned,
            self.proof_relations,
            self.proof_types,
        )
    }
}

impl TypedCrate {
    pub(super) fn write_advanced_generics(
        &self,
        out: &mut impl Write,
        order: &DefinitionOrder,
    ) -> io::Result<Counts> {
        let mut counts = Counts::default();
        if let Some(arena) = &self.contracts.quantifiers {
            for (id, clause) in arena.clauses.iter().enumerate() {
                write!(out, "quantifier {id} regions={} ", clause.regions)?;
                self.write_generic_clause(out, order, clause.predicate)?;
            }
            counts.quantifiers = arena.clauses.len();
        }
        self.write_families(out, order, &mut counts)?;
        let Some(returns) = &self.opaque_returns else {
            self.write_dispatch_proofs(out, &mut counts)?;
            return Ok(counts);
        };
        for (index, declaration) in returns.declarations.iter().enumerate() {
            let application = declaration.application;
            let Shape::Opaque(id, ..) = self.types.get(application) else {
                unreachable!()
            };
            write!(
                out,
                "opaque {index} owner={} source={} application={application} hidden=",
                order.number(id.owner),
                declaration.source,
            )?;
            if let Some(hidden) = declaration.hidden {
                write!(out, "{hidden}")?;
                counts.hidden_types += 1;
            } else {
                write!(out, "-")?;
            }
            let role = if declaration.trait_result {
                "trait-result"
            } else {
                "defining-result"
            };
            writeln!(out, " role={role} storage-proof=pending")?;
            counts.opaques += 1;
            for (bound, &(_, predicate)) in declaration.bounds.iter().enumerate() {
                write!(out, "opaque-bound id={index} index={bound} ")?;
                self.write_generic_clause(out, order, predicate)?;
                counts.opaque_bounds += 1;
            }
        }
        let mut bodies: Vec<_> = returns
            .body_results()
            .map(|(owner, result)| (order.number(owner), result))
            .collect();
        bodies.sort_unstable_by_key(|&(owner, _)| owner);
        for (owner, hidden) in bodies {
            writeln!(out, "opaque-body-result def={owner} type={hidden}")?;
            counts.opaque_body_results += 1;
        }
        let mut overrides: Vec<_> = returns.overrides.iter().collect();
        overrides.sort_unstable_by_key(|&(&(owner, id), _)| (order.number(owner), id));
        for (&(owner, id), implementation) in overrides {
            write!(
                out,
                "opaque-implementation owner={} id={id} type={} parent-regions={} regions=[",
                order.number(owner),
                implementation.template,
                implementation.parent_regions
            )?;
            for (index, region) in self
                .types
                .region_lists
                .get(implementation.regions)
                .iter()
                .enumerate()
            {
                if index != 0 {
                    write!(out, ",")?;
                }
                write!(out, "{region}")?;
            }
            writeln!(out, "]")?;
            counts.opaque_implementations += 1;
        }
        self.write_dispatch_proofs(out, &mut counts)?;
        Ok(counts)
    }

    fn write_families(
        &self,
        out: &mut impl Write,
        order: &DefinitionOrder,
        counts: &mut Counts,
    ) -> io::Result<()> {
        let Some(families) = self
            .traits
            .results
            .as_ref()
            .and_then(|results| results.families.as_ref())
        else {
            return Ok(());
        };
        let mut members: Vec<_> = families.members.iter().collect();
        members.sort_unstable_by_key(|&(&def, _)| order.number(def));
        counts.families = members.len();
        for (&def, family) in members {
            let def = order.number(def);
            let (captures, regions) = (family.captures, family.regions);
            writeln!(
                out,
                "family def={def} captures={captures} regions={regions} complete=true"
            )?;
            let mut bound = 0;
            let mut region = 0;
            for &(_, predicate) in &family.predicates {
                if let Predicate::Region(longer, shorter) = predicate {
                    writeln!(
                        out,
                        "family-region def={def} index={region} longer={longer} shorter={shorter}"
                    )?;
                    region += 1;
                } else {
                    write!(out, "family-bound def={def} index={bound} ")?;
                    self.write_generic_clause(out, order, predicate)?;
                    bound += 1;
                }
            }
            counts.family_bounds += bound;
            counts.family_regions += region;
        }
        Ok(())
    }

    fn write_dispatch_proofs(&self, out: &mut impl Write, counts: &mut Counts) -> io::Result<()> {
        let scoped = self.contracts.scoped_proofs.as_deref();
        let mut scopes = scoped
            .into_iter()
            .flat_map(|scoped| &scoped.scopes)
            .peekable();
        for (index, proof) in self.contracts.dispatch_proofs.iter().enumerate() {
            let scope = scopes.next_if(|scope| scope.proof as usize == index);
            let binders = scope.map_or(0, |scope| scope.universals);
            let layout = scope.and_then(|scope| scoped.unwrap().layout(scope));
            writeln!(
                out,
                "proof {index} body={} source={} pending",
                proof.body, proof.source
            )?;
            if let Some(Layout::Sourced(blocks)) = layout {
                let steps =
                    &scoped.unwrap().steps[blocks.steps.start as usize..blocks.steps.end as usize];
                for (source, step) in steps.iter().enumerate() {
                    writeln!(
                        out,
                        "proof-source proof={index} index={source} source={}",
                        step.source
                    )?;
                }
                counts.proof_sources += steps.len();
            }
            let groups = match layout {
                Some(Layout::Sourced(layout) | Layout::Signature(layout)) => {
                    Some(layout.groups.clone())
                }
                Some(Layout::Implementation(layout)) => Some(layout.groups.clone()),
                Some(
                    Layout::Binder(_)
                    | Layout::ExplicitBinder
                    | Layout::CallerCaptureBinder
                    | Layout::Comparisons(_),
                )
                | None => None,
            };
            if let Some(groups) = groups {
                let groups =
                    &scoped.unwrap().condition_groups[groups.start as usize..groups.end as usize];
                for (position, group) in groups.iter().enumerate() {
                    write_proof_scope(
                        out,
                        index,
                        position + 1,
                        group.parent,
                        group.universals,
                        group.depth,
                    )?;
                }
                counts.proof_scopes += groups.len();
            } else {
                write_proof_scope(out, index, 1, 0, binders, 1)?;
                counts.proof_scopes += 1;
            }
            counts.proofs += 1;
            let (start, end) = (proof.start(), proof.end());
            if start.region != end.region {
                writeln!(
                    out,
                    "proof-owned proof={index} start={} end={}",
                    start.region, end.region
                )?;
                counts.proof_owned += 1;
            }
            match layout {
                Some(Layout::Sourced(blocks)) => {
                    let steps = &scoped.unwrap().steps
                        [blocks.steps.start as usize..blocks.steps.end as usize];
                    self.write_sourced_blocks(out, counts, index, (start, end), steps)?;
                }
                Some(Layout::Signature(blocks)) => {
                    let steps = &scoped.unwrap().steps
                        [blocks.steps.start as usize..blocks.steps.end as usize];
                    write_proof_block(out, (index, 0), (0, false, 0), start.region..end.region)?;
                    let mut cursor = start;
                    for (block, step) in (1..).zip(steps) {
                        write_proof_block(
                            out,
                            (index, block),
                            (step.scope, false, 0),
                            cursor.region..step.end.region,
                        )?;
                        self.write_proof_effects(
                            out,
                            counts,
                            (index, block),
                            (cursor.effects(), step.end.effects()),
                            (0, 0),
                        )?;
                        cursor = step.end;
                    }
                    counts.proof_blocks += steps.len() + 1;
                }
                Some(Layout::Implementation(layout)) => {
                    self.write_condition_blocks(
                        out,
                        counts,
                        index,
                        (start, end),
                        (scoped.unwrap(), layout),
                    )?;
                }
                Some(
                    layout @ (Layout::Binder(_)
                    | Layout::ExplicitBinder
                    | Layout::CallerCaptureBinder),
                ) => {
                    write_proof_block(out, (index, 0), (0, false, 0), start.region..end.region)?;
                    write_proof_block(out, (index, 1), (1, false, 0), start.region..end.region)?;
                    let block = (index, 1);
                    self.write_proof_equalities(out, counts, block, start.facts..end.facts)?;
                    if let Layout::Binder(slots) = layout {
                        if slots.is_empty() {
                            write_proof_binders(
                                out,
                                counts,
                                block,
                                start.region,
                                0..end.region - start.region,
                            )?;
                        } else {
                            let slots = &scoped.unwrap().binder_slots
                                [slots.start as usize..slots.end as usize];
                            write_proof_binders(
                                out,
                                counts,
                                block,
                                start.region,
                                slots.iter().copied(),
                            )?;
                        }
                    }
                    self.write_proof_requirements(
                        out,
                        counts,
                        block,
                        start.requirements..end.requirements,
                    )?;
                    counts.proof_blocks += 2;
                }
                Some(Layout::Comparisons(compare)) => {
                    self.write_dispatch_blocks(
                        out,
                        counts,
                        index,
                        (start, end),
                        (binders, Some(compare.get())),
                    )?;
                }
                None => {
                    self.write_dispatch_blocks(out, counts, index, (start, end), (binders, None))?;
                }
            }
        }
        Ok(())
    }

    fn write_condition_blocks(
        &self,
        out: &mut impl Write,
        counts: &mut Counts,
        proof: usize,
        (start, end): (Position, Position),
        (scoped, layout): (&ScopedProofs, &ConditionLayout),
    ) -> io::Result<()> {
        write_proof_block(out, (proof, 0), (0, false, 0), start.region..end.region)?;
        let effects =
            &scoped.condition_effects[layout.effects.start as usize..layout.effects.end as usize];
        let mut cursor = start.effects();
        for effect in effects {
            self.write_proof_effects(out, counts, (proof, 0), (cursor, effect.start), (0, 0))?;
            cursor = effect.end;
        }
        self.write_proof_effects(out, counts, (proof, 0), (cursor, end.effects()), (0, 0))?;
        let mut block = 1;
        for allocation in
            &scoped.allocations[layout.allocations.start as usize..layout.allocations.end as usize]
        {
            write_proof_block(
                out,
                (proof, block),
                (allocation.scope, false, 0),
                allocation.first..allocation.end,
            )?;
            block += 1;
        }
        let groups =
            &scoped.condition_groups[layout.groups.start as usize..layout.groups.end as usize];
        for (scope, group) in groups.iter().enumerate() {
            write_proof_block(
                out,
                (proof, block),
                (scope as u32 + 1, false, 0),
                end.region..end.region,
            )?;
            let mut effect = group.first_effect;
            while let Some(id) = effect {
                let item = &effects[id.get() as usize - 1];
                self.write_proof_equalities(
                    out,
                    counts,
                    (proof, block),
                    item.start.facts..item.end.facts,
                )?;
                effect = item.next;
            }
            write_proof_binders(
                out,
                counts,
                (proof, block),
                group.first,
                0..group.universals,
            )?;
            if start.requirements != end.requirements {
                let mut effect = group.first_effect;
                while let Some(id) = effect {
                    let item = &effects[id.get() as usize - 1];
                    self.write_proof_requirements(
                        out,
                        counts,
                        (proof, block),
                        item.start.requirements..item.end.requirements,
                    )?;
                    effect = item.next;
                }
            }
            block += 1;
        }
        counts.proof_blocks += block;
        Ok(())
    }

    fn write_sourced_blocks(
        &self,
        out: &mut impl Write,
        counts: &mut Counts,
        proof: usize,
        (start, end): (Position, Position),
        steps: &[Step],
    ) -> io::Result<()> {
        write_proof_block(out, (proof, 0), (0, false, 0), start.region..end.region)?;
        let mut cursor = start;
        let mut block = 1;
        for (index, step) in steps.iter().enumerate() {
            let source = index + 1;
            if let Some(opened) = step.opened {
                write_proof_block(
                    out,
                    (proof, block),
                    (step.scope, true, source),
                    cursor.region..opened.get(),
                )?;
                cursor.region = opened.get();
                block += 1;
            }
            write_proof_block(
                out,
                (proof, block),
                (step.scope, false, source),
                cursor.region..step.end.region,
            )?;
            self.write_proof_effects(
                out,
                counts,
                (proof, block),
                (cursor.effects(), step.end.effects()),
                (0, 0),
            )?;
            write_proof_block(
                out,
                (proof, block + 1),
                (step.scope, false, source),
                step.end.region..step.end.region,
            )?;
            cursor = step.end;
            block += 2;
        }
        counts.proof_blocks += block;
        Ok(())
    }

    fn write_dispatch_blocks(
        &self,
        out: &mut impl Write,
        counts: &mut Counts,
        proof: usize,
        (first, last): (Position, Position),
        (binders, comparison): (u32, Option<u32>),
    ) -> io::Result<()> {
        let (start, end) = (first.region, last.region);
        let binder_end = start + binders;
        let blocks = [
            (0, start..end),
            (1, start..binder_end),
            (1, binder_end..end),
            (1, end..end),
        ];
        let compared = comparison
            .filter(|&slot| binder_end < slot && slot < end)
            .map(|slot| {
                [
                    (0, start..end),
                    (1, start..binder_end),
                    (1, binder_end..slot),
                    (1, slot..end),
                    (1, end..end),
                ]
            });
        let plain = [(0, start..end), (1, start..end)];
        let blocks = if binders == 0 {
            &plain[..]
        } else if let Some(compared) = &compared {
            &compared[..]
        } else if binder_end == end {
            &blocks[..3]
        } else {
            &blocks[..]
        };
        counts.proof_blocks += blocks.len();
        for (block, (scope, range)) in blocks.iter().enumerate() {
            write_proof_block(out, (proof, block), (*scope, false, 0), range.clone())?;
        }
        self.write_proof_effects(
            out,
            counts,
            (proof, blocks.len() - 1),
            (first.effects(), last.effects()),
            (first.region, binders),
        )
    }

    fn write_proof_effects(
        &self,
        out: &mut impl Write,
        counts: &mut Counts,
        (proof, block): (usize, usize),
        (start, end): (EffectPosition, EffectPosition),
        (first, binders): (u32, u32),
    ) -> io::Result<()> {
        self.write_proof_equalities(out, counts, (proof, block), start.facts..end.facts)?;
        write_proof_binders(out, counts, (proof, block), first, 0..binders)?;
        self.write_proof_requirements(
            out,
            counts,
            (proof, block),
            start.requirements..end.requirements,
        )
    }

    fn write_proof_equalities(
        &self,
        out: &mut impl Write,
        counts: &mut Counts,
        (proof, block): (usize, usize),
        range: std::ops::Range<u32>,
    ) -> io::Result<()> {
        for fact in &self.regions[range.start as usize..range.end as usize] {
            if let RegionFact::Equal { regions, .. } | RegionFact::AliasEqual { regions, .. } =
                *fact
            {
                let [left, right] = RegionFact::equality_regions(regions);
                writeln!(
                    out,
                    "proof-relation proof={proof} block={block} kind=equal left={left} right={right}"
                )?;
                counts.proof_relations += 1;
            }
        }
        Ok(())
    }

    fn write_proof_requirements(
        &self,
        out: &mut impl Write,
        counts: &mut Counts,
        (proof, block): (usize, usize),
        range: std::ops::Range<u32>,
    ) -> io::Result<()> {
        for &(_, _, predicate) in &self.contracts.uses[range.start as usize..range.end as usize] {
            match predicate {
                Predicate::Region(left, right) => {
                    writeln!(
                        out,
                        "proof-relation proof={proof} block={block} kind=outlives left={left} right={right}"
                    )?;
                    counts.proof_relations += 1;
                }
                Predicate::Type(ty, shorter) => {
                    writeln!(
                        out,
                        "proof-type proof={proof} block={block} type={ty} shorter={shorter}"
                    )?;
                    counts.proof_types += 1;
                }
                _ => {}
            }
        }
        Ok(())
    }

    pub(super) fn write_generic_clause(
        &self,
        out: &mut impl Write,
        order: &DefinitionOrder,
        predicate: Predicate,
    ) -> io::Result<()> {
        match predicate {
            Predicate::Capability(ty, cap, _) => {
                writeln!(out, "subject={ty} bound={}", capability_name(cap))
            }
            Predicate::Type(ty, region) => {
                writeln!(out, "subject={ty} bound=outlives:{region}")
            }
            Predicate::Trait(goal) => self.write_trait_application(out, order, goal),
            Predicate::ProjectionEq(left, right) => {
                writeln!(out, "subject={left} bound=projection-equal:{right}")
            }
            Predicate::ForAll(id) => writeln!(out, "forall={}", id.0),
            Predicate::Region(longer, shorter) => {
                writeln!(out, "longer={longer} bound=outlives:{shorter}")
            }
            Predicate::WellFormed(_) => unreachable!(),
        }
    }
}

fn write_proof_scope(
    out: &mut impl Write,
    proof: usize,
    scope: usize,
    parent: u32,
    binders: u32,
    depth: u32,
) -> io::Result<()> {
    writeln!(
        out,
        "proof-scope proof={proof} scope={scope} parent={parent} regions={binders} depth={depth}"
    )
}

fn write_proof_binders(
    out: &mut impl Write,
    counts: &mut Counts,
    (proof, block): (usize, usize),
    first: u32,
    binders: impl IntoIterator<Item = u32>,
) -> io::Result<()> {
    for (offset, slot) in (0..).zip(binders) {
        let region = first + offset;
        writeln!(
            out,
            "proof-relation proof={proof} block={block} kind=equal left=region:{region} right=bound:0:{slot}"
        )?;
        counts.proof_relations += 1;
    }
    Ok(())
}

fn write_proof_block(
    out: &mut impl Write,
    (proof, block): (usize, usize),
    (scope, aliases, source): (u32, bool, usize),
    range: std::ops::Range<u32>,
) -> io::Result<()> {
    writeln!(
        out,
        "proof-block proof={proof} index={block} scope={scope} aliases={aliases} source={source} start={} end={}",
        range.start, range.end
    )
}
