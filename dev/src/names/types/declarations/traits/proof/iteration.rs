use super::{
    Application, Assumptions, Checker, Evidence, Goal, List, Missing, Outcome, Primitive, Result,
    Shape, Site, Terms, TraitProof, TypeId,
};

impl TraitProof {
    pub(super) fn prove_iterator_blanket(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        (terms, assumptions): (&mut Terms, &Assumptions),
        goal: &Goal,
        (conversion, subject): (bool, Option<TypeId>),
    ) -> Result<Outcome> {
        let header = checker
            .graph
            .iteration
            .as_ref()
            .ok_or(Missing("iteration protocol"))?
            .0;
        let Some(cursor) = subject.or_else(|| terms.root(goal.subject).concrete()) else {
            return Ok(Outcome::Deferred);
        };
        if let Some((item, cursor)) = checker.slice_cursor_application(cursor, conversion) {
            return Ok(Outcome::Proven(Evidence::BuiltinIterator { item, cursor }));
        }
        if let Some(item) = checker.graph.range_element(&checker.typed.types, cursor)
            && matches!(
                checker.typed.types.get(item),
                Shape::Primitive(Primitive::Integer(_))
            )
        {
            return Ok(Outcome::Proven(Evidence::BuiltinIterator { item, cursor }));
        }
        let subject = if conversion {
            if !checker.typed.types.sized(cursor) {
                return Ok(Outcome::Missing);
            }
            cursor
        } else {
            let Shape::Reference(true, _, referent) = checker.typed.types.get(cursor) else {
                return Ok(Outcome::Missing);
            };
            referent
        };
        let application = Application {
            definition: header.iterator.definition,
            subject,
            arguments: List::EMPTY,
            lifetimes: List::EMPTY,
        };
        let prerequisite = Goal::from_application(&checker.typed.types, application);
        let outcome = self.select(checker, source, terms, assumptions, &prerequisite)?;
        let Outcome::Proven(evidence) = outcome else {
            return Ok(outcome);
        };
        let item = Self::result_from_evidence(
            checker,
            source,
            assumptions,
            header.iterator.item,
            evidence,
            None,
        )?;
        Ok(item.map_or(Outcome::Missing, |item| {
            Outcome::Proven(Evidence::BuiltinIterator { item, cursor })
        }))
    }
}
