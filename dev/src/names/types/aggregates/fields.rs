use super::super::regions::Predicate;
use super::{
    AggregateDeclarations, Aggregates, Checker, ConstructorWork, DefId, HashMap, List, Missing,
    Result, Shape, Site, Syntax, Term, Terms, TypeId,
};
use crate::names::types::FactResult;
use crate::names::types::declarations::generics::Argument;
use crate::syntax::items::Item;

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Pending,
    TailActive,
    TailComplete,
    Active,
    Complete,
}

pub(in crate::names::types) struct FieldDeclarations {
    annotations: Vec<Site>,
    first_field: usize,
    states: Vec<State>,
    constructors: HashMap<u32, (DefId, TypeId)>,
    active: u32,
    active_predicates: Vec<DefId>,
}

impl FieldDeclarations {
    pub(super) fn new(
        annotations: Vec<Site>,
        constructors: Vec<(DefId, TypeId, u32)>,
        aggregates: &Aggregates,
        source_nominals: std::ops::Range<usize>,
    ) -> Self {
        let mut states = vec![State::Complete; aggregates.nominals.len()];
        states[source_nominals].fill(State::Pending);
        Self {
            first_field: aggregates.fields.len() - annotations.len(),
            annotations,
            states,
            constructors: constructors
                .into_iter()
                .map(|(def, ty, variant)| (variant, (def, ty)))
                .collect(),
            active: 0,
            active_predicates: Vec::new(),
        }
    }
}

impl Checker<'_> {
    // Check parameter uses and variance against the written field before
    // replacing a projection. Only this owner's explicit equalities determine
    // its field storage and constructor input types.
    pub(in crate::names::types) fn apply_field_equalities(&mut self) -> Result<()> {
        use super::super::declarations::traits::Assumptions;
        if !self.typed.aggregates.has_projected_fields {
            return Ok(());
        }
        let mut equations = Assumptions::default();
        let mut roots = Vec::new();
        for index in 0..self.typed.aggregates.nominals.len() {
            let nominal = &self.typed.aggregates.nominals[index];
            if !nominal.projected_fields {
                continue;
            }
            let Shape::Aggregate(def, ..) = self.typed.types.get(nominal.ty) else {
                unreachable!()
            };
            let Some(contract) = self.typed.contracts.nominals.get(&def) else {
                continue;
            };
            equations.clear();
            for &(_, predicate) in &contract.declared {
                if let Predicate::ProjectionEq(left, right) = predicate {
                    equations.record_equation(left, right);
                }
            }
            if !equations.has_equations() {
                continue;
            }
            let source = nominal.source;
            for variant in nominal.variants.clone() {
                let range = self.typed.aggregates.variants[variant as usize]
                    .fields
                    .clone();
                roots.clear();
                roots.extend(
                    range
                        .clone()
                        .map(|field| self.typed.aggregates.fields[field as usize].ty),
                );
                equations.normalize_equations(self, source, &mut roots, 0)?;
                for (field, ty) in range.zip(roots.drain(..)) {
                    self.typed.aggregates.fields[field as usize].ty = ty;
                }
            }
        }
        Ok(())
    }

    pub(super) fn record_projected_field(&mut self, index: u32, ty: TypeId) {
        let aggregates = &mut self.typed.aggregates;
        let nominal = &mut aggregates.nominals[index as usize];
        if !nominal.projected_fields && self.typed.types.contains_projection(ty) {
            nominal.projected_fields = true;
            aggregates.has_projected_fields = true;
            aggregates.has_unparameterized_projected_fields |= matches!(
                self.typed.types.get(nominal.ty),
                Shape::Aggregate(_, _, _, List::EMPTY)
            );
        }
    }

    pub(in crate::names::types) fn complete_nominal_predicates(
        &mut self,
        def: DefId,
        source: Site,
        item: &Item,
    ) -> Result<()> {
        if self.flow.regions && !self.typed.contracts.nominals.contains_key(&def) {
            let arity = self.typed.contracts.arities.get(&def).copied();
            if arity.is_some()
                || self.parameterized(def)
                || self.children(source, item.where_clause).len() != 0
            {
                if let Some(fields) = &mut self.pending_fields {
                    if fields.active_predicates.contains(&def) {
                        return Err(self.error(source, "cycle in nominal predicate dependencies"));
                    }
                    if fields.active_predicates.len() == 128 {
                        return Err(self.error(source, "nominal predicate work budget exhausted"));
                    }
                    fields.active_predicates.push(def);
                }
                let predicates = self.nominal_predicates(def, source, item);
                if let Some(fields) = &mut self.pending_fields {
                    let completed = fields.active_predicates.pop();
                    debug_assert_eq!(completed, Some(def));
                }
                let predicates = predicates?;
                self.generics.record_nominal_bounds(def, &predicates);
                self.typed.contracts.nominals.insert(
                    def,
                    super::super::regions::nominals::Nominal::new(arity.unwrap_or(0), predicates),
                );
            }
        }
        Ok(())
    }

    pub(in crate::names::types) fn require_nominal_predicates(
        &mut self,
        def: DefId,
        index: u32,
    ) -> Result<()> {
        if self
            .pending_fields
            .as_ref()
            .is_some_and(|fields| fields.states[index as usize] != State::Complete)
            && !self.typed.contracts.nominals.contains_key(&def)
        {
            let source = self.typed.aggregates.nominals[index as usize].source;
            let item = self.item(source).clone();
            self.complete_nominal_predicates(def, source, &item)?;
        }
        Ok(())
    }

    pub(in crate::names::types) fn complete_deferred_fields(
        &mut self,
        terms: &mut Terms,
        facts: &mut Vec<(Site, Term)>,
    ) -> Result<()> {
        if let Some(fields) = &self.pending_fields {
            for index in 0..u32::try_from(fields.states.len())? {
                let source = self.typed.aggregates.nominals[index as usize].source;
                self.complete_nominal_fields(index, source, terms, facts)?;
            }
            // A constructor used by an earlier query has already been
            // published. Finish the remaining signatures from the complete
            // field templates, in variant order.
            let mut parameters = ConstructorWork::default();
            for variant in 0..u32::try_from(self.typed.aggregates.variants.len())? {
                self.complete_field_constructor(variant, &mut parameters)?;
                if self
                    .pending_fields
                    .as_ref()
                    .ok_or(Missing("pending fields"))?
                    .constructors
                    .is_empty()
                {
                    break;
                }
            }
            self.pending_fields = None;
            let aggregates = &self.typed.aggregates;
            self.typed
                .contracts
                .constructors
                .sort_unstable_by_key(|(def, _)| aggregates.constructors[def].1);
        }
        Ok(())
    }

    pub(in crate::names::types) fn require_nominal_fields(
        &mut self,
        index: u32,
        site: Site,
    ) -> Result<()> {
        if self
            .pending_fields
            .as_ref()
            .and_then(|fields| fields.states.get(index as usize))
            .is_none_or(|&state| state == State::Complete)
        {
            return Ok(());
        }
        self.complete_nominal_fields(index, site, &mut Terms::default(), &mut Vec::new())
    }

    pub(in crate::names::types) fn demand_struct_tail(
        &mut self,
        index: u32,
        site: Site,
    ) -> Result<Option<TypeId>> {
        let Some(field) = self.typed.aggregates.struct_tail(index) else {
            return Ok(None);
        };
        let state = self
            .pending_fields
            .as_ref()
            .and_then(|fields| fields.states.get(index as usize))
            .copied()
            .unwrap_or(State::Complete);
        match state {
            State::Complete | State::TailComplete => {
                return Ok(Some(self.typed.aggregates.fields[field as usize].ty));
            }
            State::Active | State::TailActive => return Ok(None),
            State::Pending => {}
        }
        let pending = self
            .pending_fields
            .as_ref()
            .ok_or(Missing("pending fields"))?;
        let annotation = pending.annotations[field as usize - pending.first_field];
        if self.graph.unwrapped(annotation).is_some_and(|annotation| {
            matches!(
                self.syntax(annotation),
                Syntax::Type(
                    crate::syntax::TypeFlavor::Array
                        | crate::syntax::TypeFlavor::Ref
                        | crate::syntax::TypeFlavor::RefMut
                        | crate::syntax::TypeFlavor::PointerConst
                        | crate::syntax::TypeFlavor::PointerMut,
                    _
                ) | Syntax::FunctionType(_)
            )
        }) {
            return Ok(None);
        }
        let fields = self
            .pending_fields
            .as_mut()
            .ok_or(Missing("pending fields"))?;
        if fields.active == 128 {
            return Err(self.error(site, "aggregate field work budget exhausted"));
        }
        fields.states[index as usize] = State::TailActive;
        fields.active += 1;
        let nominal = &self.typed.aggregates.nominals[index as usize];
        let Shape::Aggregate(def, ..) = self.typed.types.get(nominal.ty) else {
            unreachable!()
        };
        self.require_nominal_predicates(def, index)?;
        let ty =
            self.nominal_annotation(&mut Terms::default(), &mut Vec::new(), def, annotation)?;
        self.typed.aggregates.fields[field as usize].ty = ty;
        self.record_projected_field(index, ty);
        let fields = self
            .pending_fields
            .as_mut()
            .ok_or(Missing("pending fields"))?;
        fields.states[index as usize] = State::TailComplete;
        fields.active -= 1;
        Ok(Some(ty))
    }

    fn complete_nominal_fields(
        &mut self,
        index: u32,
        site: Site,
        terms: &mut Terms,
        facts: &mut Vec<(Site, Term)>,
    ) -> Result<()> {
        let fields = self
            .pending_fields
            .as_mut()
            .ok_or(Missing("pending fields"))?;
        let state = fields.states[index as usize];
        match state {
            State::Complete => return Ok(()),
            State::Active | State::TailActive => {
                if self.checking_associated_constant() {
                    let nominal = &self.typed.aggregates.nominals[index as usize];
                    return Err(self.error(nominal.source, "cycle in nominal field dependencies"));
                }
                return Err(self.error(site, "cycle in enum discriminant or constant dependencies"));
            }
            State::Pending | State::TailComplete => {}
        }
        if fields.active == 128 {
            return Err(self.error(site, "aggregate field work budget exhausted"));
        }
        fields.states[index as usize] = State::Active;
        fields.active += 1;
        let nominal = &self.typed.aggregates.nominals[index as usize];
        let Shape::Aggregate(def, ..) = self.typed.types.get(nominal.ty) else {
            unreachable!();
        };
        let source = nominal.source;
        let variants = nominal.variants.clone();
        let complete_tail = if state == State::TailComplete {
            Some(
                self.typed
                    .aggregates
                    .struct_tail(index)
                    .ok_or(Missing("completed struct tail"))?,
            )
        } else {
            None
        };
        let item = self.item(source).clone();
        self.complete_nominal_predicates(def, source, &item)?;
        for variant in variants {
            let mut fields = self.typed.aggregates.variants[variant as usize]
                .fields
                .clone();
            while let Some(field) = if self.listing.semantics {
                fields.next_back()
            } else {
                fields.next()
            } {
                if Some(field) == complete_tail {
                    continue;
                }
                let pending = self
                    .pending_fields
                    .as_ref()
                    .ok_or(Missing("pending fields"))?;
                let annotation = pending.annotations[field as usize - pending.first_field];
                let ty = self.nominal_annotation(terms, facts, def, annotation)?;
                self.typed.aggregates.fields[field as usize].ty = ty;
                self.record_projected_field(index, ty);
            }
        }
        let fields = self
            .pending_fields
            .as_mut()
            .ok_or(Missing("pending fields"))?;
        fields.states[index as usize] = State::Complete;
        fields.active -= 1;
        Ok(())
    }

    fn complete_field_constructor(
        &mut self,
        variant: u32,
        parameters: &mut ConstructorWork,
    ) -> FactResult<()> {
        if let Some((def, ty)) = self
            .pending_fields
            .as_mut()
            .ok_or(Missing("pending field declarations"))?
            .constructors
            .remove(&variant)
        {
            AggregateDeclarations::finish_constructor(self, def, ty, variant, parameters);
        }
        Ok(())
    }

    pub(in crate::names::types) fn prepare_const_referent_declarations(
        &mut self,
        site: Site,
        nominal: u32,
    ) -> Result<bool> {
        self.require_nominal_fields(nominal, site)?;
        let fields = self.typed.aggregates.variants(nominal)[0].fields.clone();
        let mut dependent = false;
        for field in fields {
            if let Some(index) = self.const_field_nominal(field) {
                self.require_nominal_fields(index, site)?;
                dependent = true;
            }
        }
        Ok(dependent)
    }

    pub(in crate::names::types) fn finish_const_referent_constructors(
        &mut self,
        ty: TypeId,
    ) -> FactResult<()> {
        let Shape::Aggregate(_, nominal, ..) = self.typed.types.get(ty) else {
            return Ok(());
        };
        let fields = self.typed.aggregates.variants(nominal)[0].fields.clone();
        let mut parameters = ConstructorWork::default();
        for field in fields {
            if let Some(index) = self.const_field_nominal(field)
                && !self.typed.aggregates.nominals[index as usize].is_enum
            {
                let variant = self.typed.aggregates.nominals[index as usize]
                    .variants
                    .start;
                self.complete_field_constructor(variant, &mut parameters)?;
            }
        }
        Ok(())
    }

    fn const_field_nominal(&self, field: u32) -> Option<u32> {
        let typed = &self.typed;
        let ty = typed.aggregates.fields[field as usize].ty;
        let Shape::Aggregate(_, nominal, _, arguments) = typed.types.get(ty) else {
            return None;
        };
        typed
            .types
            .arguments
            .get(arguments)
            .iter()
            .any(|arg| matches!(arg, Argument::Const(_)))
            .then_some(nominal)
    }

    pub(in crate::names::types) fn require_const_constructor(
        &mut self,
        def: DefId,
        site: Site,
        context: Option<TypeId>,
    ) -> Result<()> {
        if self.pending_fields.is_none() {
            return Ok(());
        }
        let constructor = self.typed.aggregates.constructors.get(&def).copied();
        let ty = constructor
            .map(|(ty, _)| ty)
            .or(self.typed.definitions[def.index()]);
        if let Some(ty) = ty
            && let Shape::Aggregate(_, index, ..) = self.typed.types.get(ty)
            && !self.typed.aggregates.nominals[index as usize]
                .variants_info
                .fieldless
        {
            self.require_nominal_fields(index, site)?;
            if let Some((_, variant)) = constructor {
                if self.typed.definitions[def.index()].is_none()
                    && let Some(applied) = context
                    && matches!(self.typed.types.get(applied),
                        Shape::Aggregate(_, nominal, _, args)
                            if nominal == index && args != List::EMPTY)
                    && !self.typed.types.has_parameters(applied)
                {
                    // The constant's expected storage determines the applied
                    // fields of this constructor. Complete their schemas
                    // before publishing the callable that consumes them.
                    self.require_const_schemas(applied)?;
                }
                self.complete_field_constructor(variant, &mut ConstructorWork::default())?;
            }
        }
        Ok(())
    }
}
