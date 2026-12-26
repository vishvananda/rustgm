use super::{
    BlockFlavor, BodyEvaluation, Checker, Children, Data, DefId, Evaluation, FactOffsets, Function,
    HashMap, HashSet, InitializerKind, IntType, Key, Missing, Operation, Result, Shape, Site,
    Syntax, Task, TypeId, TypedCrate, TypedValue, UnaryOp, Value, instances, mask, query,
};
use crate::names::types::FactResult;
use crate::names::types::store::array_length;
use crate::source::output_index;

#[derive(Clone, Copy)]
pub(in crate::names::types) struct PromotionSource {
    pub(in crate::names::types) owner: DefId,
    pub(in crate::names::types) operand: Site,
    pub(in crate::names::types) base: Site,
    pub(in crate::names::types) facts: u32,
}

#[derive(Clone, Copy)]
pub(super) enum RuntimeCheck {
    Divisor {
        kind: IntType,
        left: Site,
        right: Site,
    },
    Index {
        index: Site,
        length: u64,
    },
}

impl Checker<'_> {
    pub(in crate::names::types) fn prepare_capture_promotions(
        &mut self,
        function: Function,
        start: FactOffsets,
        promotion_start: usize,
    ) {
        if promotion_start == self.typed.contracts.promotion_inputs.len()
            && !self.typed.operations[start.operations as usize..]
                .iter()
                .any(|&(_, op)| matches!(op, Operation::Borrow(_) | Operation::IndexCall(..)))
        {
            return;
        }
        let defer = self.typed.templates.contains_key(&function.def);
        let mut inlines = Vec::new();
        if let Some(constants) = &self.typed.inline_constants {
            inlines.extend(
                constants
                    .iter()
                    .filter_map(|(&site, record)| (record.owner == function.body).then_some(site)),
            );
        }
        let mut evaluation = Evaluation::with_access(query::Access::Query(self));
        evaluation.load_query_cache();
        evaluation.outcome.deferred = defer;
        let mut indices = Vec::new();
        let mut indexed = false;
        let mut promoted = Vec::new();
        let mut sources = Vec::new();
        let operations = start.operations as usize..evaluation.checker.typed.operations.len();
        for index in operations {
            let (site, operation) = evaluation.checker.typed.operations[index];
            if let Some(source) = Self::promotion_operand(&evaluation.checker, site, operation) {
                sources.push(source);
            }
        }
        for index in promotion_start..evaluation.checker.typed.contracts.promotion_inputs.len() {
            let (_, source) = evaluation.checker.typed.contracts.promotion_inputs[index];
            sources.push(source);
        }
        let mut inline_work = InlineBorrowWork::default();
        if !inlines.is_empty() && !sources.is_empty() {
            inline_work.collect(&evaluation, &inlines, &sources);
        }
        for source in sources {
            let context = match inline_work.membership.get(&source) {
                Some(&(_, true)) => BodyEvaluation::ExtendedInitializer,
                Some(&(_, false)) => BodyEvaluation::ConstPromotion,
                None => BodyEvaluation::RuntimePromotion,
            };
            let key = Key::Body {
                index: function.facts,
                context,
            };
            if evaluation
                .promotable_place(key, source, false, &mut indices, &mut indexed)
                .is_some()
            {
                promoted.push(source);
            }
        }
        evaluation.save_query_cache();
        self.typed.contracts.promoted.extend(promoted);
    }

    fn promotion_operand(checker: &Self, site: Site, operation: Operation<TypeId>) -> Option<Site> {
        let (operand, mutable) = match operation {
            Operation::Borrow(mutable) => {
                let Syntax::Unary(UnaryOp::Borrow | UnaryOp::BorrowMut, operand) =
                    checker.syntax(site)
                else {
                    return None;
                };
                (operand, mutable)
            }
            Operation::IndexCall(_, signature, ..) => {
                let Syntax::Index(base, _) = checker.syntax(site) else {
                    return None;
                };
                let types = &checker.typed.types;
                let Shape::Function { parameters, .. } = types.get(signature) else {
                    return None;
                };
                let Shape::Reference(mutable, ..) = types.get(types.lists.get(parameters)[0])
                else {
                    return None;
                };
                (base, mutable)
            }
            _ => return None,
        };
        let operand = site.child(operand);
        let ty = checker.typed.expression_type(operand);
        (!mutable
            || checker.flow.loans
                && matches!(checker.typed.types.get(ty), Shape::Array(_, [0, 0]))
                && checker.whole_temporary(operand))
        .then_some(operand)
    }

    /// A mutable borrow is promoted only when it borrows a whole temporary.
    /// Borrowing `&mut ([], 1).0` mutably uses the tuple temporary through
    /// its field, which rustc never promotes, even though the field is `[]`.
    pub(in crate::names::types) fn whole_temporary(&self, mut site: Site) -> bool {
        loop {
            site = match self.syntax(site) {
                Syntax::Group(inner) | Syntax::Attributed(_, _, inner) => site.child(inner),
                Syntax::Expansion(children, Some(inner))
                    if self.children(site, children).next().is_none() =>
                {
                    site.child(inner)
                }
                Syntax::Field(..) | Syntax::Index(..) => return false,
                _ => return true,
            };
        }
    }

    pub(in crate::names::types) fn complete_promotions(&mut self) -> Result<()> {
        let mut data = self.typed.data.take().map(|data| *data).unwrap_or_default();
        let mut deferred = Vec::new();
        let mut metadata = Vec::new();
        let publish = self.library.is_some_and(|library| library.publish_metadata);
        self.typed.contracts.promoted =
            self.promoted_borrows(&mut data, &mut deferred, publish.then_some(&mut metadata))?;
        if !metadata.is_empty() {
            self.typed.metadata_promotions.restore(Box::new(metadata));
        }
        for (def, source, base) in deferred {
            self.typed
                .templates
                .get_mut(&def)
                .ok_or(Missing("promoted body template"))?
                .promotions
                .push((source, base));
        }
        if !data.named.is_empty()
            || !data.promoted.is_empty()
            || !data.arguments.is_empty()
            || !data.inline.is_empty()
        {
            self.typed.data = Some(Box::new(data));
        }
        self.prepare_retained_constant_storage()?;
        Ok(())
    }

    fn promoted_borrows(
        &mut self,
        data: &mut Data,
        deferred: &mut Vec<(DefId, Site, Site)>,
        mut metadata: Option<&mut Vec<PromotionSource>>,
    ) -> FactResult<HashSet<Site>> {
        let mut promoted = HashSet::default();
        // A selected associated constant can first need its metadata
        // initializer when a borrow is promoted. Load it through the same
        // demand path as ordinary constant evaluation.
        let mut evaluation = if self.metadata_work.is_some() {
            Evaluation::with_access(query::Access::Complete(self))
        } else {
            Evaluation::new(self)
        };
        std::mem::swap(&mut evaluation.products, &mut data.products);
        std::mem::swap(&mut evaluation.associated_values, &mut data.associated);
        evaluation.initializers.extend(
            data.named
                .iter()
                .enumerate()
                .map(|(index, entry)| (index, entry.value.value)),
        );
        let mut next_initializer = 0;
        let mut next_function = 0;
        let mut next_scrutinee = 0;
        let typed = &evaluation.checker.typed;
        let inline_by_owner = build_inline_by_owner(typed);
        let completed_inlines: HashSet<Site> = if evaluation.checker.constants.inspect {
            HashSet::default()
        } else {
            data.inline
                .iter()
                .filter_map(|entry| entry.value().is_some().then_some(entry.source))
                .collect()
        };
        let closures: HashMap<_, _> = typed
            .closures
            .iter()
            .filter(|body| {
                metadata.is_some()
                    || typed.templates.contains_key(&body.def)
                    || !inline_by_owner.is_empty()
            })
            .map(|body| (body.facts, (body.def, body.body)))
            .collect();
        let mut indices = Vec::new();
        let mut extending = HashSet::default();
        let mut extension_work = Vec::new();
        let mut sources = Vec::new();
        let mut inline_work = InlineBorrowWork::default();
        for end_index in 1..typed.body_facts.len() {
            let typed = &evaluation.checker.typed;
            let start = typed.body_facts[end_index - 1].operations as usize;
            let end = typed.body_facts[end_index].operations as usize;
            let index = output_index(end_index - 1)?;
            let entry = typed
                .initializers
                .get(next_initializer)
                .filter(|init| init.facts == index)
                .map(|init| {
                    let position = next_initializer;
                    next_initializer += 1;
                    (position, *init)
                });
            let initializer = entry.map(|(_, init)| init);
            let function = typed
                .functions
                .get(next_function)
                .filter(|function| function.facts == index)
                .copied();
            if function.is_some() {
                next_function += 1;
            }
            let closure = function
                .is_none()
                .then(|| closures.get(&index).copied())
                .flatten();
            let owner = function
                .map(|function| function.def)
                .or_else(|| closure.map(|(def, _)| def));
            let body_root = initializer
                .map(|init| init.value)
                .or_else(|| function.map(|function| function.body))
                .or_else(|| closure.map(|(_, body)| body));
            let template = owner.filter(|def| typed.templates.contains_key(def));
            evaluation.outcome.deferred = template.is_some()
                || initializer.is_some_and(|init| typed.traits.constant_owner(init.def).is_some());
            let context = match initializer.map(|init| init.kind) {
                Some(InitializerKind::Static) => BodyEvaluation::StaticPromotion,
                Some(_) => BodyEvaluation::ConstPromotion,
                None => BodyEvaluation::RuntimePromotion,
            };
            let mut indexed = false;
            // Collect only this body's operands. Evaluating one of them
            // can demand more bodies, so keep no references into the tables.
            sources.clear();
            sources.extend(
                typed.operations[start..end]
                    .iter()
                    .filter_map(|&(site, operation)| {
                        Self::promotion_operand(&evaluation.checker, site, operation)
                    }),
            );
            let has_operands = !sources.is_empty();
            let inputs = &typed.contracts.promotion_inputs;
            while let Some(&(body, source)) = inputs.get(next_scrutinee) {
                if body != index {
                    break;
                }
                sources.push(source);
                next_scrutinee += 1;
            }
            if let Some(init) = initializer
                && has_operands
            {
                extending.clear();
                evaluation.extended_initializer_borrows(
                    init.value,
                    &mut extending,
                    &mut extension_work,
                );
            }
            inline_work.membership.clear();
            if let Some(inlines) = body_root.and_then(|root| inline_by_owner.get(&root))
                && !sources.is_empty()
            {
                inline_work.collect(&evaluation, inlines, &sources);
            }
            let completed_initializer = evaluation.checker.graph.has_source_sysroot()
                && !evaluation.checker.constants.inspect
                && entry
                    .and_then(|(index, _)| evaluation.initializers.get(&index))
                    .is_some_and(|value| !matches!(value, Value::Unfilled));
            for &source in &sources {
                let inline = inline_work.membership.get(&source).copied();
                let in_inline = inline.is_some();
                let extends = match inline {
                    Some((_, inline_extends)) => inline_extends,
                    None => initializer.is_some() && extending.contains(&source),
                };
                let completed = match inline {
                    Some((inline_site, _)) => completed_inlines.contains(&inline_site),
                    None => completed_initializer,
                };
                if extends && completed && evaluation.extends_temporary(source, &mut indices) {
                    // The initializer has already retained and validated the
                    // allocation. Record its lifetime without executing the
                    // temporary again outside the initializer's context.
                    promoted.insert(source);
                    continue;
                }
                let source_context = if extends {
                    BodyEvaluation::ExtendedInitializer
                } else if in_inline {
                    BodyEvaluation::ConstPromotion
                } else {
                    context
                };
                let key = Key::Body {
                    index,
                    context: source_context,
                };
                evaluation.outcome.symbolic = false;
                if let Some(base) =
                    evaluation.promotable_place(key, source, completed, &mut indices, &mut indexed)
                {
                    if !in_inline
                        && let Some(def) = template
                        && (evaluation.outcome.symbolic
                            || evaluation
                                .checker
                                .typed
                                .types
                                .has_parameters(evaluation.constant_type(base)))
                    {
                        deferred.push((def, source, base));
                    } else if evaluation.checker.for_lowir
                        && (initializer.is_none() && !in_inline
                            || evaluation.checker.constants.inspect)
                        && !data.promoted.contains_key(&source)
                    {
                        let Some(value) = evaluation.retain_promotion(key, base, &mut indexed)
                        else {
                            continue;
                        };
                        data.promoted.insert(source, value);
                    }
                    promoted.insert(source);
                    if !in_inline && let (Some(owner), Some(records)) = (owner, &mut metadata) {
                        records.push(PromotionSource {
                            owner,
                            operand: source,
                            base,
                            facts: index,
                        });
                    }
                }
            }
            if indexed
                || evaluation.checker.typed.operations[start..end]
                    .first()
                    .is_some_and(|&(site, _)| evaluation.operations.contains_key(&site))
            {
                evaluation.clear_body(index, owner);
            }
        }
        data.products = evaluation.products;
        data.associated = evaluation.associated_values;
        Ok(promoted)
    }

    pub(in crate::names::types) fn complete_instance_promotions(
        &mut self,
        instances: &instances::Instances,
        first: usize,
    ) -> Result<()> {
        if !self
            .typed
            .templates
            .values()
            .any(|template| !template.promotions.is_empty())
        {
            return Ok(());
        }
        let mut data = self.typed.data.take().map(|data| *data).unwrap_or_default();
        let mut added = Vec::new();
        {
            let mut evaluation = Evaluation::with_access(query::Access::Complete(self));
            std::mem::swap(&mut evaluation.products, &mut data.products);
            evaluation.initializers.extend(
                data.named
                    .iter()
                    .enumerate()
                    .map(|(index, entry)| (index, entry.value.value)),
            );
            for instance in &instances.bodies[first..] {
                let count = evaluation.checker.typed.templates[&instance.def]
                    .promotions
                    .len();
                if count == 0 {
                    continue;
                }
                let facts = evaluation
                    .checker
                    .typed
                    .function_body(instance.def)
                    .ok_or(Missing("checked function body"))?
                    .facts;
                let key = Key::Body {
                    index: facts,
                    context: BodyEvaluation::RuntimePromotion,
                };
                evaluation.instance = Some(instance);
                let mut indexed = false;
                for index in 0..count {
                    let (source, base) =
                        evaluation.checker.typed.templates[&instance.def].promotions[index];
                    let value = evaluation.retain_runtime_promotion(key, base, &mut indexed)?;
                    added.push(value);
                    data.instance_promotions
                        .insert((instance.symbol, source), value);
                }
                evaluation.clear_body(facts, Some(instance.def));
            }
            data.products = evaluation.products;
        }
        self.typed.data = Some(Box::new(data));
        self.prepare_constant_values(&added)?;
        Ok(())
    }
}

impl Evaluation<'_, '_> {
    pub(super) fn promotion_may_drop(&self, root: Site, checked: &mut HashSet<Site>) -> bool {
        let typed = &self.checker.typed;
        if !typed.types.needs_drop(self.constant_type(root)) || checked.contains(&root) {
            return false;
        }
        // Qualify the constructed value. A call returning a drop type still
        // needs drop, even when constant execution returns an empty variant.
        let mut work = vec![root];
        while let Some(site) = work.pop() {
            let Some(ty) = typed.facts[site.file.index()][site.node.index()] else {
                return true;
            };
            let ty = self.instance.map_or(ty, |instance| instance.ty(ty));
            if !typed.types.needs_drop(ty) || !checked.insert(site) {
                continue;
            }
            if let Shape::Aggregate(_, nominal, ..) = typed.types.get(ty)
                && typed.aggregates.destructors.contains_key(&nominal)
            {
                return true;
            }
            let children = match self.checker.syntax(site) {
                Syntax::Name | Syntax::Path(..) | Syntax::Qualified(..) => match self.path(site) {
                    Ok(Ok(variant))
                        if typed.aggregates.variants[variant as usize]
                            .fields
                            .is_empty() =>
                    {
                        continue;
                    }
                    Ok(Err(index))
                        if matches!(typed.initializers[index].kind, InitializerKind::Const) =>
                    {
                        work.push(typed.initializers[index].value);
                        continue;
                    }
                    _ => return true,
                },
                Syntax::Group(inner) | Syntax::Attributed(_, _, inner) => {
                    work.push(site.child(inner));
                    continue;
                }
                Syntax::Block(BlockFlavor::Plain | BlockFlavor::Unsafe, steps, Some(inner))
                | Syntax::Expansion(steps, Some(inner))
                    if self
                        .checker
                        .children(site, steps)
                        .all(|child| !self.checker.active(child)) =>
                {
                    work.push(site.child(inner));
                    continue;
                }
                Syntax::Call(callee, args)
                    if self.constructor_callee(site.child(callee)).is_some() =>
                {
                    args
                }
                Syntax::Struct(_, fields, base) => {
                    if let Some(base) = base {
                        work.push(site.child(base));
                    }
                    for field in self
                        .checker
                        .children(site, fields)
                        .filter_map(|child| self.checker.graph.unwrapped(child))
                    {
                        let Syntax::FieldInit(_, value) = self.checker.syntax(field) else {
                            return true;
                        };
                        work.push(field.child(value));
                    }
                    continue;
                }
                Syntax::Repeat(value, _) => {
                    work.push(site.child(value));
                    continue;
                }
                Syntax::Tuple(children) | Syntax::Array(children) => children,
                _ => return true,
            };
            work.extend(
                self.checker
                    .children(site, children)
                    .filter_map(|child| self.checker.graph.unwrapped(child)),
            );
        }
        false
    }

    pub(super) fn extended_initializer_borrows(
        &self,
        root: Site,
        extending: &mut HashSet<Site>,
        work: &mut Vec<Site>,
    ) {
        let checker = &*self.checker;
        work.push(root);
        while let Some(site) = work.pop() {
            let child = |node| site.child(node);
            let children = |nodes| {
                checker
                    .children(site, nodes)
                    .filter_map(|site| checker.graph.unwrapped(site))
            };
            match checker.syntax(site) {
                Syntax::Unary(UnaryOp::Borrow, operand) => {
                    let operand = child(operand);
                    extending.insert(operand);
                    work.push(self.extending_place_base(operand));
                }
                Syntax::Group(inner) | Syntax::Attributed(_, _, inner) | Syntax::Cast(inner, _) => {
                    work.push(child(inner));
                }
                Syntax::Block(_, _, tail) | Syntax::Expansion(_, tail) => {
                    work.extend(tail.map(child));
                }
                Syntax::Array(nodes) | Syntax::Tuple(nodes) => work.extend(children(nodes)),
                Syntax::Call(callee, arguments) => {
                    if let Some(operands) = checker.graph.format_operands(site) {
                        work.extend(children(arguments).skip(1));
                        work.extend(children(operands));
                    } else if self.constructor_callee(child(callee)).is_some() {
                        work.extend(children(arguments));
                    }
                }
                Syntax::Struct(_, fields, _) => {
                    work.extend(children(fields).filter_map(|field| {
                        let Syntax::FieldInit(_, value) = checker.syntax(field) else {
                            return None;
                        };
                        Some(field.child(value))
                    }));
                }
                Syntax::If(_, yes, no) => {
                    work.push(child(yes));
                    work.extend(no.map(child));
                }
                Syntax::Match(_, arms) => work.extend(children(arms).filter_map(|arm| {
                    let Syntax::Arm(_, _, value) = checker.syntax(arm) else {
                        return None;
                    };
                    Some(arm.child(value))
                })),
                _ => {}
            }
        }
    }

    pub(super) fn extending_place_base(&self, mut site: Site) -> Site {
        loop {
            site = match self.checker.syntax(site) {
                Syntax::Group(base)
                | Syntax::Attributed(_, _, base)
                | Syntax::Unary(UnaryOp::Deref, base)
                | Syntax::Field(base, _)
                | Syntax::Index(base, _) => site.child(base),
                _ => return site,
            };
        }
    }

    fn promotable_place(
        &mut self,
        key: Key,
        source: Site,
        completed_initializer: bool,
        indices: &mut Vec<(Site, u64)>,
        indexed: &mut bool,
    ) -> Option<Site> {
        indices.clear();
        let base = self.promotion_base(source, indices)?;
        let base_ty = self.constant_type(base);
        if matches!(
            key,
            Key::Body {
                context: BodyEvaluation::RuntimePromotion,
                ..
            }
        ) && self.has_interior_mutability(base_ty)
            && self
                .path(base)
                .ok()
                .and_then(std::result::Result::ok)
                .is_none_or(|variant| {
                    !self.checker.typed.aggregates.variants[variant as usize]
                        .fields
                        .is_empty()
                })
        {
            let frozen_const =
                self.checker.references.get(&base).is_some_and(|&def| {
                    self.checker.graph.def(def).kind == crate::names::Kind::Const
                }) && self
                    .evaluate_promotion(key, base, indexed, |eval, value| {
                        !eval.value_has_interior_mutability(base_ty, value)
                    })
                    .unwrap_or(false);
            if !frozen_const {
                return None;
            }
        }
        if matches!(
            key,
            Key::Body {
                context: BodyEvaluation::ConstPromotion,
                ..
            }
        ) && indices.is_empty()
            && self.symbolic_atom(base)
        {
            return Some(base);
        }
        if self.checker.flow.loans
            && matches!(
                key,
                Key::Body {
                    context: BodyEvaluation::RuntimePromotion,
                    ..
                }
            )
        {
            return self
                .loan_promotable_value(key, base, indexed)
                .then_some(base);
        }
        // The promoted storage holds the base value. Forming the projected
        // place still evaluates its indices and checks bounds in the body.
        let lazy = self.outcome.deferred
            && matches!(
                key,
                Key::Body {
                    context: BodyEvaluation::ExtendedInitializer,
                    ..
                }
            );
        // A nested borrow passed to a const function still needs promotion
        // eligibility. The completed initializer already evaluated a whole
        // temporary with the call's concrete substitutions and retained any
        // escaping allocation. Replaying it here can lose those substitutions.
        let evaluated = completed_initializer && self.checker.whole_temporary(source);
        if !matches!(self.checker.syntax(base), Syntax::Literal(_))
            && (!self.validate_promotion(key, base)
                || !lazy
                    && !evaluated
                    && self
                        .evaluate_promotion(key, base, indexed, |_, _| ())
                        .is_err())
        {
            return None;
        }
        for &(index, length) in indices.iter() {
            let length = u128::from(length);
            let in_bounds = if lazy {
                true
            } else if let Some(scalar) = self.scalars.get(&index) {
                u128::from_ne_bytes(scalar.bits) < length
            } else {
                !self.validate_promotion(key, index)
                    || self
                        .evaluate_promotion(key, index, indexed, |_, value| value.bits())
                        .is_ok_and(|value| value < length)
            };
            if !in_bounds {
                return None;
            }
        }
        Some(base)
    }

    fn loan_promotable_value(&mut self, key: Key, base: Site, indexed: &mut bool) -> bool {
        self.loan_promotion_checks.clear();
        if matches!(self.checker.syntax(base), Syntax::Literal(_)) {
            return true;
        }
        if !self.validate_promotion(key, base) {
            return false;
        }
        // Only fault-sensitive subexpressions need scalar evaluation here.
        // The body still computes all effects and checked arithmetic.
        let mut checks = std::mem::take(&mut self.loan_promotion_checks);
        let eligible = checks.iter().all(|&check| match check {
            RuntimeCheck::Divisor { kind, left, right } => {
                match self.promotion_atom(key, right, indexed, false) {
                    Some(0) => false,
                    Some(bits) if !kind.is_signed() || bits != mask(kind) => true,
                    Some(_) => self.promotion_atom(key, left, indexed, false).map_or_else(
                        || self.symbolic_atom(left),
                        |bits| bits != (1 << (kind.width() - 1)),
                    ),
                    None => self.symbolic_atom(right),
                }
            }
            RuntimeCheck::Index { index, length } => {
                self.promotion_atom(key, index, indexed, true).map_or_else(
                    || self.symbolic_atom(index),
                    |bits| bits < u128::from(length),
                )
            }
        });
        checks.clear();
        self.loan_promotion_checks = checks;
        eligible
    }

    fn symbolic_atom(&self, mut site: Site) -> bool {
        if !self.outcome.deferred {
            return false;
        }
        loop {
            let inner = match self.checker.syntax(site) {
                Syntax::Group(inner) | Syntax::Attributed(_, _, inner) | Syntax::Cast(inner, _) => {
                    inner
                }
                Syntax::Expansion(steps, Some(inner))
                | Syntax::Block(BlockFlavor::Plain, steps, Some(inner))
                    if self
                        .checker
                        .children(site, steps)
                        .all(|child| !self.checker.active(child)) =>
                {
                    inner
                }
                _ => return self.const_parameter_at(site).is_some(),
            };
            site = site.child(inner);
        }
    }

    fn promotion_atom(
        &mut self,
        key: Key,
        original: Site,
        indexed: &mut bool,
        index: bool,
    ) -> Option<u128> {
        let mut leaf = original;
        loop {
            let inner = match self.checker.syntax(leaf) {
                Syntax::Group(inner) | Syntax::Attributed(_, _, inner) => inner,
                Syntax::Expansion(children, Some(inner))
                    if self
                        .checker
                        .children(leaf, children)
                        .all(|node| !self.checker.active(node)) =>
                {
                    inner
                }
                Syntax::Block(BlockFlavor::Plain, _, Some(inner)) | Syntax::Cast(inner, _)
                    if index =>
                {
                    inner
                }
                Syntax::Unary(UnaryOp::Negate, inner)
                    if matches!(self.checker.syntax(leaf.child(inner)), Syntax::Literal(_)) =>
                {
                    inner
                }
                Syntax::Literal(_) => break,
                Syntax::Name | Syntax::Path(..) | Syntax::Qualified(..)
                    if self.checker.references.get(&leaf).is_some_and(|&def| {
                        self.checker.graph.def(def).kind == crate::names::Kind::Const
                    }) =>
                {
                    break;
                }
                _ => return None,
            };
            leaf = leaf.child(inner);
        }
        self.evaluate_promotion(key, original, indexed, |_, value| value.bits())
            .ok()
    }

    fn promotion_base(&self, mut source: Site, indices: &mut Vec<(Site, u64)>) -> Option<Site> {
        loop {
            source = match self.checker.syntax(source) {
                Syntax::Group(inner) | Syntax::Attributed(_, _, inner) => source.child(inner),
                Syntax::Expansion(children, Some(inner))
                    if self.checker.children(source, children).next().is_none() =>
                {
                    source.child(inner)
                }
                Syntax::Field(base, _) if !self.checker.typed.autoderefs.contains_key(&source) => {
                    source.child(base)
                }
                Syntax::Index(base, index)
                    if !self.checker.typed.autoderefs.contains_key(&source) =>
                {
                    let base = source.child(base);
                    match self.checker.typed.types.get(self.constant_type(base)) {
                        Shape::Array(_, length) => {
                            indices.push((source.child(index), array_length(length)));
                        }
                        Shape::DependentArray(..) if self.outcome.deferred => {}
                        _ => return None,
                    }
                    base
                }
                Syntax::Unary(UnaryOp::Deref, _) | Syntax::Field(..) | Syntax::Index(..) => {
                    return None;
                }
                _ => return Some(source),
            };
        }
    }

    fn extends_temporary(&self, source: Site, indices: &mut Vec<(Site, u64)>) -> bool {
        indices.clear();
        self.promotion_base(source, indices).is_some_and(|base| {
            !matches!(
                self.checker.syntax(base),
                Syntax::Name | Syntax::Path(..) | Syntax::Qualified(..)
            )
        })
    }

    fn validate_promotion(&mut self, key: Key, source: Site) -> bool {
        let result = self.validate(key, source);
        if result.is_err() {
            self.clear_failed_promotion();
        }
        result.is_ok()
    }

    fn evaluate_promotion<T>(
        &mut self,
        key: Key,
        source: Site,
        indexed: &mut bool,
        inspect: impl FnOnce(&mut Self, Value) -> T,
    ) -> Result<T> {
        if !std::mem::replace(indexed, true) {
            self.index_facts(key)?;
        }
        self.tasks.push(Task::Eval(source));
        self.runtime_promotion = matches!(
            key,
            Key::Body {
                context: BodyEvaluation::RuntimePromotion,
                ..
            }
        );
        let result = self.evaluate_tasks(source, false).and_then(|value| {
            self.check_packed_borrows()?;
            Ok(inspect(self, value))
        });
        self.runtime_promotion = false;
        self.products.clear_promotion();
        self.packed_borrows.clear();
        if result.is_err() {
            self.clear_failed_promotion();
        }
        result
    }

    fn clear_failed_promotion(&mut self) {
        self.tasks.clear();
        self.static_reads = false;
        self.memory_source = None;
        self.control = None;
        self.values.clear();
        self.syntax.clear();
        self.eligibility.clear();
        self.active.clear();
        self.active_discriminants = 0;
        self.clear_associated_work();
        self.active_layouts.clear();
        self.place_stack.clear();
        self.storage_projections.clear();
        self.packed_borrows.clear();
        self.record_fields.clear();
        self.checked_roots.clear();
    }

    fn clear_body(&mut self, index: u32, owner: Option<DefId>) {
        if let Some(def) = owner {
            self.indexed_functions.remove(&def);
        }
        if let Some(inline) = &mut self.inline {
            inline.indexed_bodies.remove(&index);
        }
        let range = self.body_range(index);
        for scalar in
            &self.checker.typed.scalars[range.scalars.start as usize..range.scalars.end as usize]
        {
            self.scalars.remove(&scalar.site);
        }
        for &(site, _) in &self.checker.typed.operations
            [range.operations.start as usize..range.operations.end as usize]
        {
            self.operations.remove(&site);
        }
        for &(site, ..) in &self.checker.typed.adjustments
            [range.adjustments.start as usize..range.adjustments.end as usize]
        {
            self.deref_coercions.remove(&site);
            if let Some(calls) = &mut self.value_adjustments {
                calls.remove(&site);
            }
            self.pointer_coercions.remove(&site);
        }
    }

    fn retain_runtime_promotion(
        &mut self,
        key: Key,
        source: Site,
        indexed: &mut bool,
    ) -> Result<TypedValue> {
        let ty = self.constant_type(source);
        if matches!(self.checker.typed.types.get(ty), Shape::Array(_, [0, 0])) {
            return Ok(TypedValue {
                ty,
                value: Value::Unfilled,
            });
        }
        self.outcome.runtime_fault = false;
        self.retaining_promotion = true;
        let result = self.evaluate_promotion(key, source, indexed, |_, value| value);
        self.retaining_promotion = false;
        // The executable still performs the faulting operation before
        // forming the borrow. Its backing bytes are unobservable on abort.
        let value = match result {
            Ok(value) => value,
            Err(_) if self.outcome.runtime_fault => Value::Unfilled,
            Err(error) => return Err(error),
        };
        Ok(TypedValue { ty, value })
    }

    fn retain_promotion(
        &mut self,
        key: Key,
        source: Site,
        indexed: &mut bool,
    ) -> Option<TypedValue> {
        let ty = self.constant_type(source);
        if matches!(self.checker.typed.types.get(ty), Shape::Array(_, [0, 0])) {
            // The operand can have runtime effects, even though it does not
            // supply any bytes to the promoted array.
            return Some(TypedValue {
                ty,
                value: if self.checker.constants.inspect {
                    self.products.storage(false).pack(None, std::iter::empty())
                } else {
                    Value::Unfilled
                },
            });
        }
        // A runtime borrow has the same checked arithmetic before its
        // address is formed in both generic and non-generic bodies.
        if matches!(
            key,
            Key::Body {
                context: BodyEvaluation::RuntimePromotion,
                ..
            }
        ) {
            return self.retain_runtime_promotion(key, source, indexed).ok();
        }
        self.retaining_promotion = true;
        let value = self.evaluate_promotion(key, source, indexed, |_, value| value);
        self.retaining_promotion = false;
        value.ok().map(|value| TypedValue { ty, value })
    }
}

#[derive(Default)]
struct InlineBorrowWork {
    membership: HashMap<Site, (Site, bool)>,
    source_set: HashSet<Site>,
    inline_set: HashSet<Site>,
    extending: HashSet<Site>,
    extension_work: Vec<Site>,
    walk: Vec<Site>,
}

impl InlineBorrowWork {
    fn collect(&mut self, evaluation: &Evaluation<'_, '_>, inlines: &[Site], sources: &[Site]) {
        self.membership.clear();
        if inlines.is_empty() || sources.is_empty() {
            return;
        }
        self.source_set.clear();
        self.source_set.extend(sources.iter().copied());
        self.inline_set.clear();
        self.inline_set.extend(inlines.iter().copied());
        let checker = &*evaluation.checker;
        for &inline_site in inlines {
            self.extending.clear();
            evaluation.extended_initializer_borrows(
                inline_site,
                &mut self.extending,
                &mut self.extension_work,
            );
            self.walk.clear();
            self.walk.push(inline_site);
            while let Some(site) = self.walk.pop() {
                if site != inline_site && self.inline_set.contains(&site) {
                    continue;
                }
                if site != inline_site && self.source_set.contains(&site) {
                    self.membership
                        .insert(site, (inline_site, self.extending.contains(&site)));
                }
                push_inline_children(checker, site, &mut self.walk);
            }
        }
    }
}

fn build_inline_by_owner(typed: &TypedCrate) -> HashMap<Site, Vec<Site>> {
    let mut by_owner = HashMap::<Site, Vec<Site>>::default();
    if let Some(sources) = typed.inline_constants.as_deref() {
        for (&site, record) in sources {
            by_owner.entry(record.owner).or_default().push(site);
        }
    }
    by_owner
}

fn active_children(
    checker: &Checker<'_>,
    site: Site,
    list: Children,
) -> impl Iterator<Item = Site> {
    checker
        .children(site, list)
        .filter(|&child| checker.active(child))
}

fn push_inline_children(checker: &Checker<'_>, site: Site, walk: &mut Vec<Site>) {
    match checker.syntax(site) {
        Syntax::Group(a)
        | Syntax::Attributed(_, _, a)
        | Syntax::Unary(_, a)
        | Syntax::Cast(a, _)
        | Syntax::Field(a, _)
        | Syntax::FieldInit(_, a)
        | Syntax::TryBlock(a)
        | Syntax::Statement(a, _)
        | Syntax::Loop(a)
        | Syntax::Label(_, a)
        | Syntax::ConstClosure(a)
        | Syntax::Repeat(a, _)
        | Syntax::StreamingLoad(_, a)
        | Syntax::AssemblyValueOperand(a, ..) => walk.push(site.child(a)),
        Syntax::Binary(_, a, b)
        | Syntax::Index(a, b)
        | Syntax::LetCondition(a, b)
        | Syntax::While(a, b)
        | Syntax::For(_, a, b)
        | Syntax::AssemblyAssignment(a, b)
        | Syntax::StreamingStore(_, [a, b], _)
        | Syntax::CpuId([a, b], _) => walk.extend([site.child(a), site.child(b)]),
        Syntax::DivideWide(ops, _) => walk.extend(ops.into_iter().map(|node| site.child(node))),
        Syntax::Range(_, a, b)
        | Syntax::Let {
            value: a,
            otherwise: b,
            ..
        }
        | Syntax::ScalarAssembly(_, [a, b], _)
        | Syntax::AssemblyOperand(a, b, ..) => {
            walk.extend([a, b].into_iter().flatten().map(|node| site.child(node)));
        }
        Syntax::Return(a) | Syntax::Yield(a) | Syntax::Break(_, a) => {
            walk.extend(a.map(|node| site.child(node)));
        }
        Syntax::If(a, b, c) => {
            walk.extend(
                [Some(a), Some(b), c]
                    .into_iter()
                    .flatten()
                    .map(|node| site.child(node)),
            );
        }
        Syntax::Arm(_, guard, body) => {
            walk.extend(
                [guard, Some(body)]
                    .into_iter()
                    .flatten()
                    .map(|node| site.child(node)),
            );
        }
        Syntax::FloatAssembly(_, ops, _) | Syntax::MaskedAssembly(_, ops, _) => {
            walk.extend(ops.into_iter().flatten().map(|node| site.child(node)));
        }
        Syntax::Tuple(children)
        | Syntax::Array(children)
        | Syntax::InlineAssembly(_, children)
        | Syntax::MemoryAssembly(_, children, _) => {
            walk.extend(active_children(checker, site, children));
        }
        Syntax::Call(callee, args) => {
            walk.push(site.child(callee));
            walk.extend(active_children(checker, site, args));
            if let Some(operands) = checker.graph.format_operands(site) {
                walk.extend(active_children(checker, site, operands));
            }
        }
        Syntax::MethodCall(recv, _, args)
        | Syntax::GenericMethodCall(recv, _, args)
        | Syntax::Match(recv, args)
        | Syntax::AssemblyOutputs(recv, args) => {
            walk.push(site.child(recv));
            walk.extend(active_children(checker, site, args));
        }
        Syntax::Struct(_, fields, base) | Syntax::Expansion(fields, base) => {
            walk.extend(active_children(checker, site, fields));
            walk.extend(base.map(|node| site.child(node)));
        }
        Syntax::Block(flavor, statements, tail) => {
            if !flavor.is_resumable() {
                walk.extend(active_children(checker, site, statements));
                walk.extend(tail.map(|node| site.child(node)));
            }
        }
        Syntax::AssemblyArguments(operands, clobbers, ..) => {
            walk.extend(active_children(checker, site, operands));
            walk.extend(active_children(checker, site, clobbers));
        }
        _ => {}
    }
}
