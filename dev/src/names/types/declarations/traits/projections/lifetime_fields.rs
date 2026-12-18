use super::{
    Annotation, Goal, HashMap, List, Missing, ProjectionInputs, Region, RegionOrigin, Result,
    Shape, Site, Term, TypeId, local,
};
use crate::names::types::declarations::generics::rewrite_goal_regions;

impl Annotation<'_, '_> {
    pub(in crate::names::types) fn open_lifetime_record_field(
        &mut self,
        source: Site,
        original: TypeId,
    ) -> Result<Option<Term>> {
        let types = &self.checker.typed.types;
        let Shape::Projection(_, subject, regions, List::EMPTY) = types.get(original) else {
            return Ok(None);
        };
        let Shape::Reference(_, receiver @ Region::Bound { depth: 0, .. }, referent) =
            types.get(subject)
        else {
            return Ok(None);
        };
        if types.has_regions(referent) || regions == List::EMPTY {
            return Ok(None);
        }
        let (member, written) = self.checker.projection_goal(original);
        if self.assumed_projection(written, 0).is_some() {
            return Ok(None);
        }
        let types = &self.checker.typed.types;
        let regions = types.region_lists.get(regions);
        let unit = self
            .regions
            .as_deref_mut()
            .ok_or_else(|| self.checker.missing(source, "region facts"))?;
        let mut inline = [(Region::Erased, Region::Erased); 4];
        let mut count = 0;
        let mut wide = (regions.len() >= inline.len()).then(HashMap::default);
        for region in std::iter::once(receiver).chain(regions.iter().copied()) {
            if !matches!(region, Region::Bound { depth: 0, .. }) {
                continue;
            }
            let mut fresh = || {
                unit.fresh(
                    &mut self.checker.typed.regions,
                    source,
                    RegionOrigin::Inference,
                )
            };
            if let Some(wide) = &mut wide {
                wide.entry(region).or_insert_with(fresh);
            } else if !inline[..count].iter().any(|&(bound, _)| bound == region) {
                inline[count] = (region, fresh());
                count += 1;
            }
        }
        let applied = rewrite_goal_regions(
            &mut self.checker.typed.types,
            &mut self.substitutions,
            written,
            &|region, depth| {
                if depth == 0 {
                    if let Some(wide) = &wide {
                        wide.get(&region).copied().unwrap_or(region)
                    } else {
                        inline[..count]
                            .iter()
                            .find(|&&(bound, _)| bound == region)
                            .map_or(region, |&(_, slot)| slot)
                    }
                } else {
                    region
                }
            },
        );
        let work = self
            .local_projections
            .as_deref_mut()
            .ok_or(Missing("local projections"))?
            .pending();
        let goal = Goal::from_application(&self.checker.typed.types, applied);
        let result = work.lower(
            (self.checker, self.terms),
            (source, 0, false, ProjectionInputs::Fixed, false),
            (member, goal),
            self.projection_assumptions,
            (Some((unit, true)), None),
            (
                local::ProjectionSource::LifetimeField(original),
                false,
                false,
                false,
            ),
        )?;
        Ok(Some(result))
    }
}
