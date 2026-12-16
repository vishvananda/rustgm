use super::{
    Argument, Checker, DefId, List, Missing, Result, Selection, Shape, Site, Substitute, TypeId,
    declarations,
};
use crate::names::external::{ComparisonHeader, ComparisonMethod};
use declarations::traits::{
    Evidence, Goal, Outcome,
    comparison::{ComparisonForward, forwarded_comparison},
};

#[derive(Clone, Copy)]
pub(in crate::names::types) enum ComparisonCalls {
    Default([Option<TypeId>; 3]),
    Forward(ComparisonForward, TypeId),
    Derived(List),
}

#[cfg(test)]
const _: () = assert!(size_of::<ComparisonCalls>() == 16);

impl Selection {
    pub(super) fn prepare_comparison_call(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        index: usize,
    ) -> Result<()> {
        use ComparisonMethod::{
            Clamp, Compare, Equal, Greater, GreaterEqual, Less, LessEqual, Max, Min, NotEqual,
            PartialCompare,
        };
        let Some(header) = &checker.graph.comparison else {
            return Ok(());
        };
        let instance = &self.instances.bodies[index];
        let Some(kind) = header.method_kind(instance.def) else {
            return Ok(());
        };
        let owner = header
            .declaration(kind.owner())
            .ok_or(Missing("trait declaration"))?;
        let arguments = instance.arguments;
        let inputs = checker.typed.types.arguments.get(arguments);
        let input_type = |input: &Argument| match input {
            Argument::Type(ty) => ty.resolved_type(),
            Argument::Const(_) => unreachable!(),
        };
        let subject = input_type(&inputs[0])?;
        let rhs = inputs.get(1).map(input_type).transpose()?;
        let symbol = instance.symbol;
        let builtin = checker.builtin_comparison_scalar(owner.definition, subject, rhs);
        if kind == Equal && rhs == Some(subject) && !builtin {
            let fields = match checker.typed.types.get(subject) {
                Shape::Tuple(fields) => Some(EqualityFields::Tuple(fields)),
                Shape::Aggregate(definition, nominal, ..)
                    if checker
                        .derived_equality(kind.owner(), subject, rhs)
                        .is_some()
                        || checker.library_equality_product(definition) =>
                {
                    checker.prepare_storage_fields(subject)?;
                    let variants = checker.typed.aggregates.variants(nominal);
                    let fields = variants
                        .first()
                        .zip(variants.last())
                        .map_or(0..0, |(first, last)| first.fields.start..last.fields.end);
                    Some(EqualityFields::Nominal(fields))
                }
                _ => None,
            };
            if let Some(fields) = fields {
                let calls = self.field_equality_calls(checker, site, header, subject, &fields)?;
                return self.record_comparison(
                    site,
                    checker,
                    symbol,
                    ComparisonCalls::Derived(calls),
                );
            }
        }
        let types = &checker.typed.types;
        let forwarded = if kind.owned() {
            None
        } else {
            forwarded_comparison(
                kind.owner(),
                types.get(subject),
                rhs.map(|ty| types.get(ty)),
                |ty| Some(types.get(ty)),
            )
        };
        let forwarded = if forwarded
            .is_some_and(|(form, _, _)| form == ComparisonForward::Reference)
            && !kind.required()
        {
            // A source implementation can still supply a default for a
            // reference application outside the library blanket.
            let goal = Goal {
                definition: owner.definition,
                subject: subject.into(),
                arguments: types.arguments.get(arguments)[1..].to_vec(),
                lifetimes: List::EMPTY,
                assumption_only: false,
                origin: None,
            };
            self.terms.reset();
            let outcome =
                self.trait_proof
                    .select_callable_instance(checker, site, &mut self.terms, &goal)?;
            forwarded.filter(|_| matches!(outcome, Outcome::Proven(Evidence::Builtin)))
        } else {
            forwarded
        };
        let (methods, forward, subject, rhs) = match forwarded {
            Some((ComparisonForward::Reference, subject, rhs)) => (
                std::slice::from_ref(&kind),
                Some(ComparisonForward::Reference),
                subject,
                rhs,
            ),
            Some((ComparisonForward::Sequence, left, right)) if kind == Equal => (
                &[NotEqual][..],
                Some(ComparisonForward::Sequence),
                left,
                right,
            ),
            Some((ComparisonForward::Sequence, left, right))
                if matches!(kind, PartialCompare | Compare) =>
            {
                (
                    std::slice::from_ref(&kind),
                    Some(ComparisonForward::Sequence),
                    left,
                    right,
                )
            }
            _ => {
                let methods: &[_] = match kind {
                    NotEqual if !builtin => &[Equal],
                    Less | LessEqual | Greater | GreaterEqual if !builtin => &[PartialCompare],
                    Min | Max => &[Compare],
                    Clamp => &[LessEqual, Less, Greater],
                    _ => return Ok(()),
                };
                (methods, None, subject, rhs)
            }
        };
        let mut items = [None; 3];
        let parent_depth = self.work.len();
        for (index, &method) in methods.iter().enumerate() {
            items[index] =
                Some(self.comparison_callable(checker, site, header, method, subject, rhs)?);
            // Complete the earlier call's dependencies before selecting the
            // next call in a generated body, as for source call sites.
            if index + 1 != methods.len() {
                self.visit_dependencies(checker, parent_depth)?;
            }
        }
        let calls = if let Some(forward) = forward {
            ComparisonCalls::Forward(
                forward,
                items[0].ok_or(Missing("forwarded comparison method"))?,
            )
        } else {
            ComparisonCalls::Default(items)
        };
        self.record_comparison(site, checker, symbol, calls)
    }

    fn record_comparison(
        &mut self,
        site: Site,
        checker: &Checker<'_>,
        symbol: DefId,
        calls: ComparisonCalls,
    ) -> Result<()> {
        self.storage
            .charge(size_of::<(DefId, ComparisonCalls)>(), checker, site)?;
        self.instances
            .comparison_calls
            .get_or_insert_with(Box::default)
            .insert(symbol, calls);
        Ok(())
    }

    fn field_equality_calls(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        header: &ComparisonHeader,
        subject: TypeId,
        fields: &EqualityFields,
    ) -> Result<List> {
        let count = match fields {
            EqualityFields::Tuple(fields) => checker.typed.types.lists.get(*fields).len(),
            EqualityFields::Nominal(fields) => fields.len(),
        };
        self.storage
            .charge(count * size_of::<TypeId>(), checker, site)?;
        let mut items = Vec::with_capacity(count);
        let parent_depth = self.work.len();
        for index in 0..count {
            let ty = match fields {
                EqualityFields::Tuple(fields) => checker.typed.types.lists.get(*fields)[index],
                EqualityFields::Nominal(fields) => checker
                    .typed
                    .aggregates
                    .field_type(subject, fields.start + u32::try_from(index)?),
            };
            items.push(self.comparison_callable(
                checker,
                site,
                header,
                ComparisonMethod::Equal,
                ty,
                Some(ty),
            )?);
            if index + 1 != count {
                self.visit_dependencies(checker, parent_depth)?;
            }
        }
        Ok(checker.typed.types.lists.intern(&items))
    }

    fn comparison_callable(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        header: &ComparisonHeader,
        method: ComparisonMethod,
        subject: TypeId,
        rhs: Option<TypeId>,
    ) -> Result<TypeId> {
        let def = header.method(method)?;
        let owner = header
            .declaration(method.owner())
            .ok_or(Missing("trait declaration"))?;
        let rhs = owner.rhs.map(|_| rhs.unwrap_or(subject));
        let typed = &mut checker.typed;
        let item = typed.definition_type(def)?;
        let Shape::Item(_, signature, ..) = typed.types.get(item) else {
            unreachable!()
        };
        let bind = |def| {
            if owner.subject == def {
                Some(subject.into())
            } else if owner.rhs == Some(def) {
                rhs.map(Argument::from)
            } else {
                None
            }
        };
        let mut arguments = [subject.into(), subject.into()];
        if let Some(rhs) = rhs {
            arguments[1] = rhs.into();
        }
        let arguments = typed
            .types
            .arguments
            .intern(&arguments[..=usize::from(rhs.is_some())]);
        self.terms.reset();
        let mut substitute =
            Substitute::new(&mut typed.types, &mut self.terms, checker.graph, site, bind);
        let signature = substitute.apply(signature)?;
        let signature = substitute.finish_term(signature)?;
        let item = typed
            .types
            .intern(Shape::Item(def, signature, arguments, List::EMPTY));
        self.select_callable(checker, site, None, item, def, arguments)?;
        Ok(item)
    }
}

enum EqualityFields {
    Tuple(List),
    Nominal(std::ops::Range<u32>),
}
