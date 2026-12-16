use super::aggregates::Aggregates;
use super::declarations::generics::Argument;
use super::declarations::traits::{Application, Assumptions, TraitProof};
use super::regions::Predicate;
use super::store::{List, Primitive, Shape};
use super::terms::Terms;
use super::{Checker, DefId, Graph, HashMap, Result, Site, TypeId, Types, regions};
use crate::fasthash::HashSet;
use crate::names::external::ComparisonTrait;
use crate::names::source_bindings::Role;
use crate::names::types::FactResult;

pub(super) const PARTIAL_EQ: u8 = 1;
pub(super) const EQ: u8 = 2;

#[derive(Default)]
pub(super) struct Equality {
    completed: HashMap<(TypeId, bool), bool>,
    visited: HashMap<TypeId, usize>,
    nodes: Vec<Node>,
    parents: Vec<(usize, Option<usize>)>,
    invalid: Vec<usize>,
}

struct Node {
    ty: TypeId,
    parents: Option<usize>,
    valid: bool,
}

impl Equality {
    // Equality through references can be recursive. A type fails precisely
    // when a rejected dependency can reach it through the reverse edges.
    pub(super) fn supports(
        &mut self,
        types: &Types,
        aggregates: &Aggregates,
        ty: TypeId,
        eq: bool,
    ) -> FactResult<bool> {
        self.supports_in_environment(types, aggregates, ty, eq, false)
    }

    fn supports_in_environment(
        &mut self,
        types: &Types,
        aggregates: &Aggregates,
        ty: TypeId,
        eq: bool,
        assume_derive_parameters: bool,
    ) -> FactResult<bool> {
        if let Some(&complete) = self.completed.get(&(ty, eq)) {
            return Ok(complete);
        }
        self.visited.clear();
        self.nodes.clear();
        self.parents.clear();
        self.invalid.clear();
        self.node(ty);
        let mut next = 0;
        while next < self.nodes.len() {
            let ty = self.nodes[next].ty;
            let valid = match types.get(ty) {
                Shape::Primitive(Primitive::Float(_)) => !eq,
                Shape::Never
                | Shape::Primitive(_)
                | Shape::Pointer(..)
                | Shape::Function { .. } => true,
                Shape::Parameter(..) => assume_derive_parameters,
                Shape::Item(..)
                | Shape::Closure(..)
                | Shape::Projection(..)
                | Shape::Opaque(..)
                | Shape::Future(..)
                | Shape::Coroutine(..)
                | Shape::Generator(..)
                | Shape::Object(..)
                | Shape::Foreign(_) => false,
                Shape::Array(child, _)
                | Shape::DependentArray(child, _)
                | Shape::Pattern(child, _)
                | Shape::Reference(_, _, child)
                | Shape::Slice(child) => {
                    self.depend(next, child, eq);
                    true
                }
                Shape::Tuple(list) => {
                    for &child in types.lists.get(list) {
                        self.depend(next, child, eq);
                    }
                    true
                }
                Shape::Aggregate(_, nominal, _, arguments) => {
                    let flags = aggregates.nominals[nominal as usize].derives.equality;
                    let valid = flags & if eq { EQ } else { PARTIAL_EQ } != 0;
                    if valid {
                        for &argument in types.arguments.get(arguments) {
                            if let Argument::Type(ty) = argument {
                                self.depend(next, ty.resolved_type()?, eq);
                            }
                        }
                        for variant in aggregates.variants(nominal) {
                            for field in variant.fields.clone() {
                                self.depend(next, aggregates.field_type(ty, field), eq);
                            }
                        }
                    }
                    valid
                }
            };
            if !valid {
                self.reject(next);
            }
            next += 1;
        }
        while let Some(index) = self.invalid.pop() {
            let mut edge = self.nodes[index].parents;
            while let Some(parent) = edge {
                let (index, rest) = self.parents[parent];
                self.reject(index);
                edge = rest;
            }
        }
        self.completed
            .extend(self.nodes.iter().map(|node| ((node.ty, eq), node.valid)));
        Ok(self.nodes[0].valid)
    }

    fn node(&mut self, ty: TypeId) -> usize {
        *self.visited.entry(ty).or_insert_with(|| {
            let index = self.nodes.len();
            self.nodes.push(Node {
                ty,
                parents: None,
                valid: true,
            });
            index
        })
    }

    fn reject(&mut self, index: usize) {
        if self.nodes[index].valid {
            self.nodes[index].valid = false;
            self.invalid.push(index);
        }
    }

    fn depend(&mut self, parent: usize, ty: TypeId, eq: bool) {
        if let Some(&complete) = self.completed.get(&(ty, eq)) {
            if !complete {
                self.reject(parent);
            }
            return;
        }
        let child = self.node(ty);
        let link = self.nodes[child].parents.replace(self.parents.len());
        self.parents.push((parent, link));
    }
}

pub(super) struct SourcePatternEquality {
    partial_eq: DefId,
    structural: DefId,
    compared: HashSet<TypeId>,
    structural_types: HashSet<TypeId>,
    traits: TraitProof,
    terms: Terms,
    regions: regions::Proof,
}

impl SourcePatternEquality {
    pub(super) fn new(graph: &Graph) -> Option<Self> {
        Some(Self {
            partial_eq: graph.role(Role::PartialEq)?,
            structural: graph.role(Role::StructuralPartialEq)?,
            compared: HashSet::default(),
            structural_types: HashSet::default(),
            traits: TraitProof::default(),
            terms: Terms::default(),
            regions: regions::Proof::default(),
        })
    }

    pub(super) fn check_root(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        ty: TypeId,
    ) -> Result<()> {
        if !self.compared.insert(ty) {
            return Ok(());
        }
        let arguments = checker
            .typed
            .types
            .arguments
            .intern(&[Argument::Type(ty.into())]);
        let goal = Application {
            definition: self.partial_eq,
            subject: ty,
            lifetimes: List::EMPTY,
            arguments,
        };
        self.require(
            checker,
            site,
            goal,
            "constant pattern type must implement PartialEq",
        )
    }

    pub(super) fn check_node(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        ty: TypeId,
    ) -> Result<()> {
        if !matches!(checker.typed.types.get(ty), Shape::Aggregate(..))
            || !self.structural_types.insert(ty)
        {
            return Ok(());
        }
        let goal = Application {
            definition: self.structural,
            subject: ty,
            lifetimes: List::EMPTY,
            arguments: List::EMPTY,
        };
        self.require(
            checker,
            site,
            goal,
            "constant pattern requires structural equality for each matched type",
        )
    }

    fn require(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        goal: Application,
        message: &str,
    ) -> Result<()> {
        let assumptions = Assumptions::default();
        self.regions.start(0, 0, &[]);
        if !self.traits.prove_application(
            checker,
            site,
            &mut self.terms,
            &assumptions,
            goal,
            &mut self.regions,
        )? {
            return Err(checker.error(site, message));
        }
        self.regions
            .prove_capabilities(&checker.typed, checker.graph, site, [])?;
        self.regions.check(checker.graph, site)
    }
}

impl Checker<'_> {
    pub(super) fn check_equality_derives(&mut self) -> Result<()> {
        if self.graph.has_source_sysroot() {
            // Source derives are ordinary implementations with checked bounds and bodies.
            return Ok(());
        }
        let mut generic_equality = None;
        let mut proof = None;
        for index in 0..self.typed.aggregates.nominals.len() {
            let typed = &self.typed;
            let aggregates = &typed.aggregates;
            let nominal = &aggregates.nominals[index];
            let flags = nominal.derives.equality;
            if flags == 0 {
                continue;
            }
            let (source, subject) = (nominal.source, nominal.ty);
            let error = |message| self.graph.type_diagnostic(source, message);
            if flags & PARTIAL_EQ != 0
                && nominal.repr.packed != 0
                && aggregates
                    .variants(u32::try_from(index)?)
                    .iter()
                    .flat_map(|variant| aggregates.fields(variant))
                    .any(|field| !typed.types.is_copy(field.ty))
            {
                return Err(error(
                    "derived PartialEq on a packed struct requires Copy fields",
                ));
            }
            // Constant patterns use their own structural facts. If a field
            // has a manual comparison, validate the derive through trait proof.
            let generic = typed.types.has_parameters(subject);
            let equality = if generic {
                generic_equality.get_or_insert_with(Box::<Equality>::default)
            } else {
                &mut self.equality
            };
            let partial = flags & PARTIAL_EQ != 0
                && equality.supports_in_environment(
                    &typed.types,
                    aggregates,
                    subject,
                    false,
                    generic,
                )?;
            let total = flags & EQ == 0
                || equality.supports_in_environment(
                    &typed.types,
                    aggregates,
                    subject,
                    true,
                    generic,
                )?;
            for (kind, proven) in [
                (ComparisonTrait::PartialEq, partial),
                (ComparisonTrait::Eq, total),
            ] {
                if proven {
                    continue;
                }
                // Eq may use a manual PartialEq for Self.
                let manual_supertrait =
                    kind == ComparisonTrait::PartialEq && flags & PARTIAL_EQ == 0;
                let message = match (kind, manual_supertrait) {
                    (_, true) => "Eq requires a PartialEq implementation",
                    (ComparisonTrait::PartialEq, _) => {
                        "derived PartialEq requires every field to implement PartialEq"
                    }
                    _ => "derived Eq requires every field to implement Eq",
                };
                if !self.for_lowir
                    || !proof
                        .get_or_insert_with(Box::<DeriveProof>::default)
                        .check(self, source, subject, kind, manual_supertrait)?
                {
                    return Err(self.graph.type_diagnostic(source, message));
                }
            }
        }
        Ok(())
    }
}

#[derive(Default)]
struct DeriveProof {
    traits: TraitProof,
    terms: Terms,
    regions: regions::Proof,
    assumptions: Assumptions,
    predicates: Vec<(Site, Predicate)>,
}

impl DeriveProof {
    fn check(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        subject: TypeId,
        kind: ComparisonTrait,
        manual_supertrait: bool,
    ) -> Result<bool> {
        let header = checker.graph.comparison.as_deref();
        let definition = |kind| {
            header?
                .declaration(kind)
                .map(|declaration| declaration.definition)
        };
        let Some(trait_) = definition(kind) else {
            return Ok(false);
        };
        let bound_kind = if manual_supertrait {
            ComparisonTrait::Eq
        } else {
            kind
        };
        let bound = definition(bound_kind).unwrap_or(trait_);
        checker.reserve_comparison()?;
        let Shape::Aggregate(owner, nominal, lifetimes, arguments) =
            checker.typed.types.get(subject)
        else {
            unreachable!()
        };
        let types = &mut checker.typed.types;
        let count = u32::try_from(types.region_lists.get(lifetimes).len())?;
        let goal = comparison_goal(types, trait_, kind, subject);
        self.assumptions.clear();
        self.predicates.clear();
        if !manual_supertrait {
            self.predicates.push((source, Predicate::Trait(goal)));
        }
        for index in 0..types.arguments.get(arguments).len() {
            let Argument::Type(param) = types.arguments.get(arguments)[index] else {
                continue;
            };
            let goal = comparison_goal(
                types,
                bound,
                if bound == trait_ { kind } else { bound_kind },
                param.resolved_type()?,
            );
            self.predicates.push((source, Predicate::Trait(goal)));
        }
        self.assumptions.extend(checker, owner, source)?;
        self.assumptions
            .extend_predicates(checker, source, &self.predicates)?;
        if manual_supertrait {
            return self.prove(checker, source, count, goal);
        }
        for variant in checker.typed.aggregates.nominals[nominal as usize]
            .variants
            .clone()
        {
            for field in checker.typed.aggregates.variants[variant as usize]
                .fields
                .clone()
            {
                let ty = checker.typed.aggregates.fields[field as usize].ty;
                let goal = comparison_goal(&mut checker.typed.types, trait_, kind, ty);
                if !self.prove(checker, source, count, goal)? {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    fn prove(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        lifetimes: u32,
        goal: Application,
    ) -> Result<bool> {
        self.regions.start(lifetimes, 0, &[]);
        for &(site, predicate) in &self.assumptions.implied {
            self.regions
                .predicate(&checker.typed, predicate, true, site);
        }
        if !self.traits.prove_application(
            checker,
            source,
            &mut self.terms,
            &self.assumptions,
            goal,
            &mut self.regions,
        )? {
            return Ok(false);
        }
        self.regions
            .prove_capabilities(&checker.typed, checker.graph, source, [])?;
        self.regions.check(checker.graph, source)?;
        Ok(true)
    }
}

pub(super) fn comparison_goal(
    types: &mut Types,
    definition: DefId,
    kind: ComparisonTrait,
    subject: TypeId,
) -> Application {
    let arguments = if kind == ComparisonTrait::PartialEq {
        types.arguments.intern(&[subject.into()])
    } else {
        List::EMPTY
    };
    Application {
        definition,
        subject,
        arguments,
        lifetimes: List::EMPTY,
    }
}
