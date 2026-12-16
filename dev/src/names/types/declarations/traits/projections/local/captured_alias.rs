use super::super::super::generics::rewrite_goal_regions;
use super::super::captured::CapturedReceiver;
use super::aliases::ResolvedAlias;
use super::{
    Application, Checker, DefId, Goal, HashMap, HeaderMatch, Implementation, LocalProjections,
    Missing, ProjectionHeader, Region, RegionUnit, Result, Shape, Site, Term, Terms, TraitProof,
    TypeId, quantify_lifetimes, regions,
};

pub(super) struct CaptureScope<'a, 'b> {
    pub(super) member: DefId,
    pub(super) unit: &'a mut RegionUnit,
    pub(super) aliases: &'a mut regions::BodyAliases<'b>,
    pub(super) resolved: &'a mut Option<CapturedReceiver>,
}

#[derive(Default)]
pub(super) struct AliasApplications {
    pending: Option<Site>,
    applied: HashMap<TypeId, TypeId>,
}

impl LocalProjections {
    pub(super) fn match_captured_header(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        (source, goal): (Site, &Goal),
        implementation: Implementation,
        request: ProjectionHeader,
        scope: CaptureScope<'_, '_>,
    ) -> Result<Option<HeaderMatch>> {
        let CaptureScope {
            member,
            unit,
            aliases,
            resolved,
        } = scope;
        let types = &checker.typed.types;
        let subject = terms.root(goal.subject);
        if subject.concrete().is_some()
            || !matches!(terms.shape(types, subject), Some(Shape::Aggregate(..)))
            || !goal.arguments.is_empty()
            || !CapturedReceiver::captures(types, goal.lifetimes, request.nesting, aliases.count)
        {
            return Ok(None);
        }
        let Some(receiver) = CapturedReceiver::of(checker, implementation, member) else {
            return Ok(None);
        };
        let Some(lifetimes) = TraitProof::projection_header_lifetimes(types, implementation, goal)
        else {
            return Ok(None);
        };
        let type_checkpoint = types.checkpoint();
        let revision = checker.type_publication_revision();
        let (first, facts, count, deferred) = (
            unit.next,
            checker.typed.regions.len(),
            aliases.aliases.len(),
            *aliases.deferred,
        );
        aliases.open(unit, &mut checker.typed, source);
        let work = self.quantified_aliases.get_or_insert_with(Box::default);
        for _ in 0..2 {
            quantify_lifetimes(
                checker,
                source,
                unit,
                implementation.universals,
                &mut work.lifetimes,
            );
            receiver.retain_subject(
                &mut checker.typed.types,
                &mut work.substitute,
                &work.lifetimes,
            );
        }
        // The outer lifetime arguments determine all impl lifetimes. Match
        // the header directly in that scope before it supplies the type hole.
        let applied = self.proof.try_projection_header(
            checker,
            source,
            terms,
            goal,
            implementation,
            ProjectionHeader {
                witness: Some(unit.next),
                ..request
            },
            Some((request.nesting, lifetimes)),
        );
        if let Ok(Ok(applied)) = applied {
            *resolved = Some(receiver);
            return Ok(Some(applied));
        }
        if revision == checker.type_publication_revision() {
            checker.typed.types.rewind(type_checkpoint);
        }
        checker.typed.regions.truncate(facts);
        unit.next = first;
        aliases.aliases.truncate(count);
        *aliases.deferred = deferred;
        applied.map(|_| None)
    }

    pub(super) fn retain_captured_alias(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        (source, nesting, member): (Site, u32, DefId),
        goal: &Goal,
        receiver: CapturedReceiver,
        applied: &HeaderMatch,
        unit: &mut RegionUnit,
        aliases: &regions::BodyAliases<'_>,
    ) -> Result<ResolvedAlias> {
        let application = goal
            .resolve(&mut checker.typed.types, terms)
            .map_err(|failure| checker.error(source, failure.message()))?
            .ok_or(Missing("resolved projection"))?;
        Self::original(
            checker,
            member,
            Application {
                subject: receiver.implementation.application.subject,
                ..application
            },
        );
        let original = Self::original(checker, member, application);
        let work = self
            .quantified_aliases
            .as_mut()
            .ok_or(Missing("quantified aliases"))?;
        let types = &mut checker.typed.types;
        let open = |region, inner| match region {
            Region::Bound { depth, index } if depth == nesting + inner => {
                aliases.aliases[index as usize]
            }
            _ => region,
        };
        let scoped = rewrite_goal_regions(types, &mut work.substitute, application, &open);
        Self::original(checker, member, scoped);
        let Shape::Reference(mutable, Region::Bound { index, .. }, referent) =
            checker.typed.types.get(receiver.result)
        else {
            unreachable!();
        };
        let result = checker.typed.types.intern(Shape::Reference(
            mutable,
            applied.lifetimes[index as usize],
            referent,
        ));
        quantify_lifetimes(
            checker,
            source,
            unit,
            receiver.implementation.universals,
            &mut work.lifetimes,
        );
        receiver.retain_subject(
            &mut checker.typed.types,
            &mut work.substitute,
            &work.lifetimes,
        );
        checker.typed.types.intern(Shape::Reference(
            mutable,
            work.lifetimes[index as usize],
            referent,
        ));
        work.captured.get_or_insert_with(Box::default).pending = Some(source);
        Ok(ResolvedAlias { original, result })
    }

    pub(in crate::names::types) fn finish_captured_alias_application(
        &mut self,
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        site: Site,
        root: Term,
        aliases: &regions::BodyAliases<'_>,
    ) -> Result<Option<Term>> {
        let Some(work) = &mut self.quantified_aliases else {
            return Ok(None);
        };
        let Some(captured) = work
            .captured
            .as_mut()
            .filter(|work| work.pending == Some(site))
        else {
            return Ok(None);
        };
        captured.pending = None;
        let Some(written) = terms
            .finish_known(&mut checker.typed.types, root)
            .map_err(|failure| checker.error(site, failure.message()))?
        else {
            return Ok(None);
        };
        let types = &mut checker.typed.types;
        // This body uses one immutable caller alias mapping. Repeated
        // annotations with the same written signature share its opening.
        captured.applied.entry(written).or_insert_with(|| {
            work.substitute.reset();
            work.substitute
                .rewrite(types, written, 0, &|region, inner| match region {
                    Region::Bound { depth, index } if depth == inner => aliases
                        .aliases
                        .get(index as usize)
                        .copied()
                        .unwrap_or(region),
                    _ => region,
                })
        });
        Ok(Some(written.into()))
    }

    pub(in crate::names::types) fn captured_callable(&self, written: TypeId) -> Option<TypeId> {
        self.quantified_aliases
            .as_ref()?
            .captured
            .as_ref()?
            .applied
            .get(&written)
            .copied()
    }
}
