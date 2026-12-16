//! Borrow alignment is a property of a typed place, even when execution
//! cannot reach it. These sites never become statements in the body CFG.
//! Keep their typed pattern selections until inference is complete.
use super::patterns::{Capture, Kind, PatternId};
use super::{Checker, Missing, Result, Site, Syntax, TypeId, layout::Alignments, store::Shape};

#[derive(Default)]
pub(super) struct DeadPlaces {
    borrows: Vec<Site>,
    patterns: Vec<(Site, PatternId, bool)>,
}

impl DeadPlaces {
    pub(super) fn borrow(&mut self, operand: Site) {
        self.borrows.push(operand);
    }

    pub(super) fn pattern(&mut self, input: Site, pattern: PatternId, guarded: bool) {
        self.patterns.push((input, pattern, guarded));
    }
}

impl Checker<'_> {
    pub(super) fn check_dead_places(&self) -> Result<()> {
        let places = &self.dead_places;
        if !self.typed.loan_profile
            || places.borrows.is_empty() && places.patterns.is_empty()
            || !self
                .typed
                .aggregates
                .nominals
                .iter()
                .any(|item| item.repr.packed != 0)
        {
            return Ok(());
        }
        let mut alignments = Alignments::default();
        for &operand in &places.borrows {
            if let Some(pack) = self.dead_place_packing(operand) {
                let ty = self.typed.facts[operand.file.index()][operand.node.index()]
                    .ok_or(Missing("typed borrow operand"))?;
                self.check_dead_alignment(&mut alignments, operand, ty, pack)?;
            }
        }
        let patterns = &self.typed.patterns;
        let mut stack = Vec::new();
        for &(input, root, guarded) in &places.patterns {
            stack.push((root, self.dead_place_packing(input)));
            while let Some((id, packing)) = stack.pop() {
                let node = patterns.nodes[id.index()];
                match node.kind {
                    Kind::Deref { pattern, .. } => stack.push((pattern, None)),
                    Kind::Product { fields, .. } | Kind::Slice { fields, .. } => {
                        let next = self.field_packing(node.input, packing);
                        stack.extend(
                            patterns.fields[fields.indices()]
                                .iter()
                                .map(|field| (field.pattern, next)),
                        );
                    }
                    Kind::Or(edges) => stack.extend(
                        patterns.alternatives[edges.indices()]
                            .iter()
                            .map(|&id| (id, packing)),
                    ),
                    Kind::Bind {
                        capture,
                        subpattern,
                        ..
                    } => {
                        if let Some(pack) = packing
                            && (guarded || matches!(capture, Capture::Ref(..)))
                        {
                            self.check_dead_alignment(
                                &mut alignments,
                                node.source,
                                node.input,
                                pack,
                            )?;
                        }
                        if let Some(child) = subpattern {
                            stack.push((child, packing));
                        }
                    }
                    Kind::Wildcard | Kind::Range(_) | Kind::Text(_) => {}
                }
            }
        }
        Ok(())
    }

    fn check_dead_alignment(
        &self,
        alignments: &mut Alignments,
        site: Site,
        ty: TypeId,
        packing: u32,
    ) -> Result<()> {
        let aggregates = &self.typed.aggregates;
        let alignment = alignments.get(&self.typed.types, aggregates, self.graph, ty, |id| {
            aggregates.discriminant(id)
        })?;
        if alignment > packing {
            return Err(self.error(site, "reference to an unaligned packed field"));
        }
        Ok(())
    }

    fn field_packing(&self, owner: TypeId, outer: Option<u32>) -> Option<u32> {
        if let Shape::Aggregate(_, nominal, ..) = self.typed.types.get(owner) {
            let packing = self.typed.aggregates.nominals[nominal as usize].repr.packed;
            if packing != 0 {
                return Some(outer.map_or(packing, |value| value.min(packing)));
            }
        }
        outer
    }

    // Walk outward through inline storage only. An explicit or implicit
    // dereference starts a new place with its own alignment guarantee.
    fn dead_place_packing(&self, mut site: Site) -> Option<u32> {
        let mut packing = None;
        loop {
            match self.syntax(site) {
                Syntax::Group(inner)
                | Syntax::Attributed(_, _, inner)
                | Syntax::Expansion(_, Some(inner)) => site = site.child(inner),
                Syntax::Field(base, _) | Syntax::Index(base, _) => {
                    site = site.child(base);
                    let Some(owner) = self.typed.facts[site.file.index()][site.node.index()] else {
                        break;
                    };
                    if matches!(
                        self.typed.types.get(owner),
                        Shape::Reference(..) | Shape::Pointer(..)
                    ) {
                        break;
                    }
                    packing = self.field_packing(owner, packing);
                }
                _ => break,
            }
        }
        packing
    }
}
