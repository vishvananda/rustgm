use super::{
    Application, Argument, Assumptions, Checker, DefId, Dispatch, DispatchEquation, Evidence,
    ExpansionError, GenericKind, HashSet, Implementation, List, Missing, NonZeroU32, Predicate,
    Region, Result, Shape, Site, Substitute, Terms, TraitProof, TypeEnvironment, TypeId, Types,
    projections, regions,
};
use crate::names::source_bindings::Role;
use crate::names::types::FactResult;
use crate::names::types::terms::{Failure, Relation};
use crate::source::Span;
use crate::syntax::Syntax;
mod families;
mod return_bounds;

impl Checker<'_> {
    fn written_method_signature(&self, source: Site) -> Option<TypeId> {
        let (written, _) = self.typed.normalized_node(source)?;
        let Shape::Item(_, signature, ..) = self.typed.types.get(written) else {
            return None;
        };
        Some(signature)
    }

    // An override can omit the trait's Self bound. Its body uses the
    // written projection only if its own environment repeats the header.
    pub(in crate::names::types) fn assumed_method_signature(
        &self,
        source: Site,
        method: DefId,
        assumptions: &Assumptions,
    ) -> Option<Shape<TypeId>> {
        let signature = self.written_method_signature(source)?;
        let owner = self.typed.associated.trait_impl_method_owner(method)?;
        let goal = self
            .typed
            .traits
            .results
            .as_ref()?
            .impl_application(owner)?;
        (!goal.has_runtime_inputs(&self.typed) && assumptions.contains(goal))
            .then(|| self.typed.types.get(signature))
    }

    /// Inside a trait implementation, `Self::Member` names the member's
    /// selected type, while a trait's clause instantiated at the
    /// implementation names `<Self as Trait>::Member`. A premise repeating
    /// the implementation's header, written or inherited from a Self bound,
    /// leaves that projection without a normal form. Spell the
    /// implementation's own members as its items do, alternating with the
    /// environment's equalities, if given, which can name such a member.
    pub(super) fn own_member_spelling(
        &mut self,
        implementation: Implementation,
        (source, environment): (Site, Option<&Assumptions>),
        predicate: Predicate,
    ) -> Result<Option<Predicate>> {
        let Some(results) = &self.typed.traits.results else {
            return Ok(None);
        };
        let members: Vec<DefId> = results
            .members(implementation.owner)
            .iter()
            .map(|&(member, _)| member)
            .collect();
        let Application {
            subject,
            lifetimes,
            arguments,
            ..
        } = implementation.application;
        let mut equations = Assumptions::default();
        for member in members {
            if self.family(member).is_some() {
                continue;
            }
            let selected = self.selected_associated_result(
                source,
                member,
                implementation.owner,
                List::EMPTY,
                List::EMPTY,
            )?;
            let projection = self
                .typed
                .types
                .intern(Shape::Projection(member, subject, lifetimes, arguments));
            equations.record_equation(projection, selected);
        }
        if !equations.has_equations() {
            return Ok(None);
        }
        let mut spelled = predicate;
        // A member's selected type can name another member through the
        // environment; a few rounds reach the written types' fixed point.
        for _ in 0..4 {
            let previous = spelled;
            for scope in environment.into_iter().chain([&equations]) {
                spelled = match spelled {
                    Predicate::Trait(goal) => {
                        Predicate::Trait(scope.normalize_application_equations(self, source, goal)?)
                    }
                    Predicate::ProjectionEq(left, right) => {
                        let Shape::Projection(member, _, _, inputs) = self.typed.types.get(left)
                        else {
                            return Ok(None);
                        };
                        let mut roots = [right];
                        scope.normalize_equations(self, source, &mut roots, 0)?;
                        let (_, goal) = self.projection_goal(left);
                        let applied = scope.normalize_application_equations(self, source, goal)?;
                        let left = if applied == goal {
                            left
                        } else {
                            let types = &mut self.typed.types;
                            let family = types.arguments.family_arguments(inputs);
                            let arguments = types.arguments.with_family(applied.arguments, family);
                            types.intern(Shape::Projection(
                                member,
                                applied.subject,
                                applied.lifetimes,
                                arguments,
                            ))
                        };
                        Predicate::ProjectionEq(left, roots[0])
                    }
                    _ => return Ok(None),
                };
            }
            if spelled == previous {
                break;
            }
        }
        Ok((spelled != predicate).then_some(spelled))
    }

    /// How often the implementation method `method` names the
    /// implementation's own `member` as `Self::Member` in its clause at
    /// `site`: in that bound or equality, and in the subject the bound
    /// shares with the other bounds of its where predicate.
    fn written_own_member(
        &self,
        (method, site): (Site, Site),
        (implementation, member): (DefId, DefId),
    ) -> usize {
        let Some(item) = self
            .typed
            .traits
            .results
            .as_ref()
            .and_then(|results| results.find_definition(implementation, member))
        else {
            return 0;
        };
        let arena = &self.graph.modules.file(site.file).arena;
        let within =
            |inner: Span, outer: Span| outer.start <= inner.start && inner.end <= outer.end;
        let clause = arena.node(site.node).span;
        let subject = (method.file == site.file)
            .then(|| {
                self.children(method, self.item(method).where_clause)
                    .find_map(|predicate| match self.syntax(predicate) {
                        Syntax::Where(_, subject, _)
                            if within(clause, arena.node(predicate.node).span) =>
                        {
                            Some(arena.node(subject).span)
                        }
                        _ => None,
                    })
            })
            .flatten();
        // An equality inside a trait bound is a clause of its own.
        let equalities: Vec<Span> = if matches!(self.syntax(site), Syntax::Bound(..)) {
            arena
                .nodes()
                .filter(|(_, node)| {
                    matches!(node.kind, Syntax::Constraint(..)) && within(node.span, clause)
                })
                .map(|(_, node)| node.span)
                .collect()
        } else {
            Vec::new()
        };
        arena
            .nodes()
            .filter(|&(node, syntax)| {
                matches!(syntax.kind, Syntax::Path(..))
                    && ((within(syntax.span, clause)
                        && !equalities
                            .iter()
                            .any(|&equality| within(syntax.span, equality)))
                        || subject.is_some_and(|subject| within(syntax.span, subject)))
                    && self.references.get(&site.child(node)) == Some(&item)
            })
            .count()
    }

    fn inspect_written_source_member(&self, goal: Application) -> bool {
        self.inspect_source_resumables()
            || self.inspect_legacy_receivers()
                && self.graph.role(Role::Deref) == Some(goal.definition)
                && (self.graph.role(Role::Pin).is_some()
                    || self.legacy_reference_input(goal.subject).is_some())
    }
}

const STRONGER: &str = "implementation method imposes a stronger generic requirement";
pub(super) const LIFETIME: &str = "implementation method lifetime contract does not satisfy trait: required lifetime does not outlive its target";
const PROJECTED_SIGNATURE: &str =
    "implementation method signature does not match its trait declaration";

// Generic parameters with their arguments, and clauses with their sites.
type Bindings = [(DefId, Argument)];
type Clauses = Vec<(Site, Predicate)>;

// The trait method's promises that name the implementation's own members,
// with the members' selected types, as the implementation's clauses read.
#[derive(Default)]
struct SelectedPromises {
    clauses: Clauses,
    // The index of each clause's written promise.
    sources: Vec<usize>,
    members: Vec<DefId>,
    // A promise implies the implementation's own trait. rustc then prefers
    // that premise, which keeps the members abstract, and compares the
    // clauses as written: a selected type is not its member's spelling.
    shadowed: bool,
}

// The written promises and their selected forms.
#[derive(Clone, Copy)]
struct Promised<'a> {
    written: &'a Clauses,
    selected: &'a SelectedPromises,
}

#[derive(Default)]
pub(super) struct Conformance {
    assumptions: Assumptions,
    comparison_header: Option<Box<Assumptions>>,
    substitutions: regions::substitute::Substituter,
    signature_substitution: super::super::generics::substitute::Scratch,
    expected_regions: Vec<Region>,
    actual_regions: Vec<Region>,
    opened_regions: Vec<Region>,
    selected_region_indices: Vec<u32>,
    matched_lifetimes: Vec<Region>,
    promises: Vec<(Site, Predicate)>,
    selected_promises: SelectedPromises,
    promise_arguments: Vec<(DefId, Argument)>,
    result_roots: Vec<(TypeId, u32)>,
    comparison_types: Option<Box<super::proof::PredicateTypeGraph>>,
    declared_arguments: Vec<(DefId, Argument)>,
    selected_arguments: Vec<(DefId, Argument)>,
    family_results: families::Results,
    opaque_family_equation: Option<Box<DispatchEquation>>,
}

// How often `ty` names `member` at the implementation's Self.
fn member_occurrences(types: &Types, ty: TypeId, (member, subject): (DefId, TypeId)) -> usize {
    if !types.contains_projection(ty) {
        return 0;
    }
    let count = |ty| member_occurrences(types, ty, (member, subject));
    let list = |list| {
        types
            .lists
            .get(list)
            .iter()
            .map(|&ty| count(ty))
            .sum::<usize>()
    };
    let arguments = |list| {
        types
            .arguments
            .get(list)
            .iter()
            .filter_map(|argument| match *argument {
                Argument::Type(ty) => ty.concrete(),
                Argument::Const(_) => None,
            })
            .map(count)
            .sum::<usize>()
    };
    match types.get(ty) {
        Shape::Projection(found, inner, _, inputs) => {
            usize::from(found == member && inner == subject) + count(inner) + arguments(inputs)
        }
        Shape::Object(_, bounds) => types
            .object_bound_list(bounds)
            .iter()
            .map(|bound| {
                bound
                    .inputs()
                    .map_or(0, |inputs| arguments(inputs.arguments))
                    + bound.result().map_or(0, count)
            })
            .sum(),
        Shape::Aggregate(_, _, _, inputs) | Shape::Opaque(_, _, _, inputs) => arguments(inputs),
        Shape::Item(_, signature, inputs, _) => count(signature) + arguments(inputs),
        Shape::Closure(_, signature, inputs, environment) => {
            count(signature) + count(environment) + arguments(inputs)
        }
        Shape::Function {
            parameters, result, ..
        } => count(result) + list(parameters),
        Shape::Tuple(elements) => list(elements),
        Shape::Pointer(_, child)
        | Shape::Reference(_, _, child)
        | Shape::Array(child, _)
        | Shape::DependentArray(child, _)
        | Shape::Pattern(child, _)
        | Shape::Slice(child) => count(child),
        _ => 0,
    }
}

#[derive(Default)]
pub(in crate::names::types::declarations) struct SourceMethodViews {
    regions: regions::substitute::Substituter,
    opened: Vec<Region>,
    scratch: super::super::generics::substitute::Scratch,
}

impl SourceMethodViews {
    pub(in crate::names::types::declarations) fn reserve(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        goal: Application,
        selected: DefId,
    ) -> Result<()> {
        let name = checker.graph.def(selected).name;
        let Some(&declared) = checker
            .typed
            .traits
            .method_names
            .get(&(goal.definition, name))
        else {
            return Ok(());
        };
        if !checker.generics.range(declared).is_empty()
            || !checker.generics.range(selected).is_empty()
        {
            return Ok(());
        }
        let written = signature(checker, declared)?;
        let actual = checker.typed.types.get(signature(checker, selected)?);
        if !matches!(actual, Shape::Function { binders: 1.., .. })
            || checker.typed.types.contains_projection(written)
        {
            return Ok(());
        }
        let types = &checker.typed.types;
        let lifetimes = types.region_lists.get(goal.lifetimes).to_vec();
        let arguments = types.arguments.get(goal.arguments).to_vec();
        let self_def = checker.typed.traits.schemas[&goal.definition].self_def;
        let mut environment = TypeEnvironment::new(
            checker,
            source,
            (self_def, goal.subject),
            goal.definition,
            &lifetimes,
            &arguments,
        );
        let expected = environment
            .type_substitution()
            .function_shape(written, &mut self.scratch)?;
        if expected == actual {
            retain_comparison_types(
                &mut self.regions,
                &mut self.opened,
                &mut environment.checker.typed.types,
                [expected, actual],
                0,
            );
        }
        Ok(())
    }
}

impl Conformance {
    pub(super) fn check_method(
        &mut self,
        checker: &mut Checker<'_>,
        implementation: Implementation,
        method: Dispatch,
        trait_proof: &mut TraitProof,
        terms: &mut Terms,
        proof: &mut regions::Proof,
    ) -> Result<()> {
        let source = checker.graph.def(method.selected).source_site()?;
        self.rigid_parameters(checker, method, source)?;
        let expected = signature(checker, method.declaration)?;
        let actual = signature(checker, method.selected)?;
        let goal = implementation.application;
        let schema = checker.typed.traits.schemas[&goal.definition];
        let rigid = self.declared_arguments.len();
        let scoped_promises = checker.for_lowir
            && checker.graph.has_source_sysroot()
            && checker.method_has_self_trait_bound(source, implementation.owner);
        self.select_result_arguments(
            checker,
            source,
            implementation.owner,
            (goal.definition, method.declaration),
            (expected, scoped_promises),
        )?;
        let promised_arguments = self.select_promise_arguments(
            checker,
            source,
            (implementation.owner, goal.definition, method.declaration),
            (rigid, scoped_promises, schema.self_def),
        )?;
        let arguments = checker.typed.types.arguments.get(goal.arguments).to_vec();
        let universals = self.method_regions(checker, method, source, implementation)?;
        if checker.inspect_traits && universals != 0 {
            self.retain_comparison_result_scope(checker, expected, goal.definition, universals);
        }
        let mut environment = TypeEnvironment::new(
            checker,
            source,
            (schema.self_def, goal.subject),
            goal.definition,
            &self.expected_regions,
            &arguments,
        );
        // The method's own predicates can keep an associated result abstract.
        // Apply their Self and generic inputs before normalizing in that scope.
        Self::instantiate_promises(
            &mut environment,
            (goal.definition, method.declaration),
            (
                &self.declared_arguments[..promised_arguments],
                &self.promise_arguments,
            ),
            (&mut self.promises, &mut self.selected_promises),
        )?;
        environment.extra = &self.declared_arguments;
        let actual = Self::scope_signature(
            &mut environment,
            (expected, actual),
            (goal, rigid),
            (&self.promises, &self.selected_arguments),
            (&mut self.assumptions, &mut self.signature_substitution),
        )?;
        if environment
            .checker
            .typed
            .opaque_returns
            .as_ref()
            .is_some_and(|returns| returns.contains_owner(method.declaration))
        {
            let expected = return_bounds::open_declared_signature(
                &mut environment,
                expected,
                universals,
                (&self.expected_regions, &mut self.opened_regions),
                &mut self.signature_substitution,
            )?;
            return self.check_opaque_method(
                environment.checker,
                implementation,
                method,
                source,
                (expected, actual, universals),
                (trait_proof, terms, proof),
            );
        }
        let expected = if universals == 0
            && environment.checker.inspect_generics
            && !environment.checker.typed.types.has_regions(actual)
        {
            environment
                .checker
                .static_family_signature(expected)
                .unwrap_or(expected)
        } else {
            expected
        };
        if environment.checker.inspect_generics
            && implementation.universals != 0
            && universals == implementation.universals
            && let Some(structural) = families::prepare_captured_family_result(
                &mut environment,
                (implementation, source),
                [expected, actual],
                (
                    &self.expected_regions,
                    &self.actual_regions,
                    &mut self.opened_regions,
                ),
                &mut self.signature_substitution,
            )?
        {
            let checker = environment.checker;
            self.check_captured_family_result(
                checker,
                (implementation, method, source),
                actual,
                structural,
                (terms, proof),
            )?;
            return self.check_requirements(
                checker,
                implementation,
                method,
                source,
                (trait_proof, terms, proof),
            );
        }
        if environment.checker.inspect_generics
            && let Some(shapes) = families::prepare_explicit_family_result(
                &mut environment,
                (implementation.owner, source),
                (expected, actual),
                (universals, &self.expected_regions),
                &mut self.signature_substitution,
            )?
        {
            let checker = environment.checker;
            self.check_explicit_family_result(
                checker,
                (implementation, method, source),
                (actual, universals),
                shapes,
                (terms, proof),
            )?;
            return self.check_requirements(
                checker,
                implementation,
                method,
                source,
                (trait_proof, terms, proof),
            );
        }
        let closed_projection = environment.checker.inspect_source_types()
            && rigid == 0
            && !scoped_promises
            && environment.checker.closed_trait(goal)
            && Self::has_only_projected_output(&environment.checker.typed.types, expected, actual);
        if environment.checker.inspect_written_source_member(goal)
            && rigid != self.declared_arguments.len()
            && environment
                .checker
                .typed
                .types
                .contains_projection(expected)
        {
            let selected = environment.extra;
            environment.extra = &self.declared_arguments[..rigid];
            Self::retain_written_source_signature(
                &mut environment,
                [expected, actual],
                universals,
                (
                    &mut self.substitutions,
                    &mut self.opened_regions,
                    &mut self.signature_substitution,
                ),
            )?;
            environment.extra = selected;
        }
        if universals == 0
            && self.can_compare_erased(environment.checker, expected, actual, closed_projection)
        {
            let [expected, actual] = Self::erased_comparison(
                &mut environment,
                [expected, actual],
                (rigid, &self.selected_arguments),
                (terms, source),
                (
                    &mut self.substitutions,
                    &mut self.opened_regions,
                    &mut self.signature_substitution,
                ),
                closed_projection.then(|| {
                    self.comparison_types
                        .get_or_insert_with(Box::default)
                        .as_mut()
                }),
            )?;
            let checker = environment.checker;
            self.start_proof(checker, implementation, method, source, proof, universals)?;
            Self::compare_local_shapes(checker, source, terms, proof, [actual, expected])?;
            return self.check_requirements(
                checker,
                implementation,
                method,
                source,
                (trait_proof, terms, proof),
            );
        }
        let opened = signature_arguments(&self.expected_regions, &mut self.opened_regions);
        let associated = (environment.checker.inspect_generics && universals != 0)
            .then(|| {
                environment
                    .checker
                    .borrowed_projected_output(method.declaration, true)
                    .or_else(|| {
                        environment
                            .checker
                            .borrowed_projected_output(method.declaration, false)
                    })
            })
            .flatten()
            .map(|(member, _)| member);
        let expected = families::specialize_signature(
            &mut environment,
            expected,
            opened,
            &mut self.signature_substitution,
        )?;
        let checker = environment.checker;
        self.compare_method_signatures(
            checker,
            (source, implementation, method),
            (expected, actual, universals),
            (associated, rigid),
            (trait_proof, terms, proof),
        )
    }

    fn compare_method_signatures(
        &mut self,
        checker: &mut Checker<'_>,
        (source, implementation, method): (Site, Implementation, Dispatch),
        (expected, actual, universals): (TypeId, TypeId, u32),
        (associated, rigid): (Option<DefId>, usize),
        (trait_proof, terms, proof): (&mut TraitProof, &mut Terms, &mut regions::Proof),
    ) -> Result<()> {
        let goal = implementation.application;
        if checker.inspect_generics && universals != 0 {
            families::retain_erased_family_input(
                checker,
                source,
                [expected, actual],
                &mut self.substitutions,
            );
        }
        let actual = open_signature(
            &mut self.substitutions,
            &mut checker.typed.types,
            actual,
            &self.actual_regions,
            &mut self.opened_regions,
        );
        let actual =
            Self::selected_type_substitution(&self.selected_arguments, checker, terms, source)
                .apply(actual)?
                .resolved_type()?;
        if checker.inspect_generics
            && universals == 0
            && let Shape::Function {
                result,
                binders: 1..,
                ..
            } = checker.typed.types.get(expected)
            && checker.borrowed_family_projection(result)
        {
            self.retain_family_comparison(checker, expected, actual)?;
        }
        let written_expected = expected;
        let mut roots = [actual, expected];
        let inherited = checker.for_lowir
            && checker.graph.has_source_sysroot()
            && checker
                .typed
                .traits
                .specialization_parent(implementation.owner)
                .is_some();
        checker.normalize_owned_signature_results(
            source,
            implementation.owner,
            &mut roots,
            inherited,
        )?;
        let mut proof_started = false;
        let language_hook = checker.graph.iteration_trait(goal.definition).is_some()
            || checker.graph.operator_trait(goal.definition).is_some();
        let [actual, expected] = Self::compare_signature_shapes(
            checker,
            source,
            terms,
            (roots, language_hook),
            |checker, roots| {
                self.start_proof(checker, implementation, method, source, proof, universals)?;
                proof_started = true;
                self.normalize_comparison(
                    checker,
                    implementation,
                    source,
                    roots,
                    (trait_proof, proof),
                )
            },
        )?;
        if checker.listing.semantics {
            let types = &mut checker.typed.types;
            let shapes = [types.get(expected), types.get(actual)];
            let written = associated
                .filter(|_| rigid != self.declared_arguments.len())
                .map(|member| types.intern(goal.projection(member)));
            retain_comparison_types_with_projection(
                &mut self.substitutions,
                &mut self.opened_regions,
                types,
                shapes,
                (universals, written),
            );
        }
        if checker.inspect_generics
            && written_expected != expected
            && let Shape::Function {
                result: written, ..
            } = checker.typed.types.get(written_expected)
            && let Shape::Function {
                result: selected, ..
            } = checker.typed.types.get(expected)
        {
            self.family_results
                .retain_nested(checker, &mut self.substitutions, written, selected);
        }
        if !proof_started {
            self.start_proof(checker, implementation, method, source, proof, universals)?;
        }
        Self::compare_regions(checker, source, proof, actual, expected);
        self.check_requirements(
            checker,
            implementation,
            method,
            source,
            (trait_proof, terms, proof),
        )
    }

    // The trait's promises can shadow selection even when the override
    // omits the Self bound, or a supertrait supplies it indirectly.
    fn scope_signature(
        environment: &mut TypeEnvironment<'_, '_, '_>,
        (expected, actual): (TypeId, TypeId),
        (goal, rigid): (Application, usize),
        (promises, selected): (&Clauses, &Bindings),
        (assumptions, scratch): (
            &mut Assumptions,
            &mut super::super::generics::substitute::Scratch,
        ),
    ) -> Result<TypeId> {
        let arguments = environment.extra;
        if arguments.len() == rigid
            || goal.has_runtime_inputs(&environment.checker.typed)
            || !promises.iter().any(|&(_, predicate)| {
                matches!(predicate, Predicate::Trait(bound) if bound.subject == goal.subject)
            })
        {
            return Ok(actual);
        }
        let source = environment.source;
        assumptions.clear();
        assumptions.extend_predicates(environment.checker, source, promises)?;
        if !assumptions.contains(goal) {
            return Ok(actual);
        }
        // Compare the projections as written. When they already agree,
        // keep the ordinary selected signature in the semantic listing.
        environment.extra = &arguments[..rigid];
        let written = environment
            .checker
            .written_method_signature(source)
            .unwrap_or(actual);
        if written != actual
            && environment.checker.listing.semantics
            && environment
                .type_substitution()
                .function_shape(expected, scratch)?
                == Self::selected_type_substitution(
                    selected,
                    environment.checker,
                    &mut environment.terms,
                    source,
                )
                .function_shape(written, scratch)?
        {
            environment.extra = arguments;
            return Ok(actual);
        }
        Ok(written)
    }

    fn method_promise_count(checker: &Checker<'_>, trait_def: DefId, method: DefId) -> usize {
        checker
            .owner_predicates(method)
            .len()
            .saturating_sub(checker.owner_predicates(trait_def).len())
    }

    fn select_result_arguments(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        implementation: DefId,
        (trait_def, method): (DefId, DefId),
        (expected, scoped_promises): (TypeId, bool),
    ) -> Result<()> {
        let source_promises = !scoped_promises
            && checker.for_lowir
            && checker.graph.has_source_sysroot()
            && checker
                .typed
                .traits
                .results
                .as_ref()
                .is_some_and(|results| {
                    !results.members(implementation).is_empty()
                        || checker
                            .typed
                            .traits
                            .specialization_parent(implementation)
                            .is_some()
                });
        let types = &checker.typed.types;
        if !types.contains_projection(expected) && !source_promises {
            return Ok(());
        }
        let Shape::Function {
            parameters, result, ..
        } = types.get(expected)
        else {
            unreachable!();
        };
        self.result_roots.clear();
        self.result_roots.extend(
            types
                .lists
                .get(parameters)
                .iter()
                .copied()
                .chain([result])
                .map(|ty| (ty, 0)),
        );
        if source_promises {
            let method_promises = Self::method_promise_count(checker, trait_def, method);
            for &(_, premise) in &checker.owner_predicates(method)[..method_promises] {
                let (premise, depth) = match premise {
                    Predicate::ForAll(id) => {
                        let clause = checker.typed.quantified(id);
                        (clause.predicate, 1)
                    }
                    _ => (premise, 0),
                };
                checker
                    .typed
                    .predicate_type_roots(premise, |ty| self.result_roots.push((ty, depth)))?;
            }
        }
        self.declared_arguments
            .extend(checker.selected_result_types(
                source,
                self.result_roots.iter().copied(),
                implementation,
                None,
            )?);
        Ok(())
    }

    // The implementation spells its own `Self::Member` as the selected type,
    // while a promise can keep the projection at the implementation's Self,
    // for instance where a Self bound leaves it abstract. The member has one
    // value in this implementation, so the proof also assumes each promise
    // with the selected types, as the implementation's requirements read.
    // Returns how many declared arguments the written promises apply: the
    // rigid ones where the method's own Self bound keeps results abstract,
    // as the course profile also reads it.
    fn select_promise_arguments(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        (implementation, trait_def, method): (DefId, DefId, DefId),
        (rigid, scoped, trait_self): (usize, bool, DefId),
    ) -> Result<usize> {
        // Omitting a bound in the impl does not remove it from the trait's
        // promise. Keep its member projections available to the shadowing
        // check even when the signature itself names the selected type.
        let mut scoped = scoped
            || (!checker.graph.has_source_sysroot()
                && checker.method_has_self_trait_bound(source, implementation));
        let sized = checker.graph.role(Role::Sized);
        self.promise_arguments.clear();
        self.selected_promises.members.clear();
        self.result_roots.clear();
        let method_promises = Self::method_promise_count(checker, trait_def, method);
        for &(_, premise) in &checker.owner_predicates(method)[..method_promises] {
            let (premise, depth) = match premise {
                Predicate::ForAll(id) => (checker.typed.quantified(id).predicate, 1),
                _ => (premise, 0),
            };
            if let Predicate::Trait(bound) = premise
                && Some(bound.definition) != sized
                && matches!(checker.typed.types.get(bound.subject), Shape::Parameter(id, _) if id == trait_self)
            {
                scoped = true;
            }
            checker
                .typed
                .predicate_type_roots(premise, |ty| self.result_roots.push((ty, depth)))?;
        }
        let promised = if scoped {
            rigid
        } else {
            self.declared_arguments.len()
        };
        if self.result_roots.is_empty() {
            return Ok(promised);
        }
        let used = &self.declared_arguments[..promised];
        let mut selected = checker.selected_result_types(
            source,
            self.result_roots.iter().copied(),
            implementation,
            None,
        )?;
        selected.retain(|&(member, _)| used.iter().all(|&(known, _)| known != member));
        if !selected.is_empty() {
            self.promise_arguments.extend_from_slice(used);
            self.selected_promises
                .members
                .extend(selected.iter().map(|&(member, _)| member));
            self.promise_arguments.extend(selected);
        }
        Ok(promised)
    }

    // The trait method's clauses at the implementation, as written and, where
    // they name the implementation's own members, with the selected types.
    fn instantiate_promises<'a>(
        environment: &mut TypeEnvironment<'a, '_, '_>,
        (trait_def, method): (DefId, DefId),
        (declared, selected): (&'a Bindings, &'a Bindings),
        (promises, selected_promises): (&mut Clauses, &mut SelectedPromises),
    ) -> Result<()> {
        environment.extra = declared;
        promises.clear();
        let count = Self::method_promise_count(environment.checker, trait_def, method);
        for index in 0..count {
            let (site, predicate) = environment.checker.owner_predicates(method)[index];
            promises.push((site, environment.predicate(predicate)?));
        }
        selected_promises.clauses.clear();
        selected_promises.sources.clear();
        if selected.is_empty() {
            return Ok(());
        }
        environment.extra = selected;
        for (index, &(site, promise)) in promises.iter().enumerate() {
            let (_, predicate) = environment.checker.owner_predicates(method)[index];
            let instantiated = environment.predicate(predicate)?;
            if instantiated != promise {
                selected_promises.clauses.push((site, instantiated));
                selected_promises.sources.push(index);
            }
        }
        Ok(())
    }

    fn has_only_projected_output(types: &Types, expected: TypeId, actual: TypeId) -> bool {
        let Shape::Function {
            parameters, result, ..
        } = types.get(expected)
        else {
            unreachable!()
        };
        let projection = match types.get(result) {
            Shape::Reference(_, _, referent) => referent,
            _ => result,
        };
        matches!(types.get(projection), Shape::Projection(..))
            && !types.has_regions(projection)
            && !types.contains_projection(actual)
            && types
                .lists
                .get(parameters)
                .iter()
                .all(|&ty| !types.contains_projection(ty))
    }

    fn can_compare_erased(
        &self,
        checker: &Checker<'_>,
        expected: TypeId,
        actual: TypeId,
        closed_projection: bool,
    ) -> bool {
        checker.listing.semantics
            && (closed_projection
                || !checker.graph.has_source_sysroot()
                || !checker.typed.types.contains_projection(expected))
            && !checker.contains_family_projection(expected)
            && !checker.contains_family_projection(actual)
            && !self.expected_regions.is_empty()
            && self
                .expected_regions
                .iter()
                .all(|&region| region == Region::Erased)
    }

    fn erased_comparison(
        environment: &mut TypeEnvironment<'_, '_, '_>,
        [expected, actual]: [TypeId; 2],
        (rigid, selected): (usize, &[(DefId, Argument)]),
        (terms, source): (&mut Terms, Site),
        (substitutions, opened, scratch): (
            &mut regions::substitute::Substituter,
            &mut Vec<Region>,
            &mut super::super::generics::substitute::Scratch,
        ),
        closed: Option<&mut super::proof::PredicateTypeGraph>,
    ) -> Result<[Shape<TypeId>; 2]> {
        let replacements = environment.extra;
        // Retain the declared projection at the comparison's concrete Self
        // before replacing it with the selected implementation's result.
        let written = if replacements.len() != rigid
            && (closed.is_some()
                || environment.checker.inspect_generics
                    && matches!(environment.checker.typed.types.get(expected),
                Shape::Function { result, .. }
                if matches!(environment.checker.typed.types.get(result), Shape::Projection(..))))
        {
            environment.extra = &replacements[..rigid];
            let written = environment
                .type_substitution()
                .function_shape(expected, scratch)?;
            environment.extra = replacements;
            Some(written)
        } else {
            None
        };
        let substituted = environment
            .type_substitution()
            .function_shape(expected, scratch)?;
        let checker = &mut *environment.checker;
        let actual = Self::selected_type_substitution(selected, checker, terms, source)
            .function_shape(actual, scratch)?;
        let types = &mut checker.typed.types;
        retain_comparison_types(
            substitutions,
            opened,
            types,
            [written.unwrap_or(substituted), actual],
            0,
        );
        let mut expected = substituted;
        if let Some(graph) = closed
            && let Shape::Function { ref mut result, .. } = expected
        {
            checker.normalize_closed_result_graph_with(
                source,
                std::slice::from_mut(result),
                None,
                projections::MISSING_IMPLEMENTATION,
                graph,
            )?;
        }
        if written.is_some() || expected != substituted {
            retain_comparison_types(
                substitutions,
                opened,
                &mut checker.typed.types,
                [expected, actual],
                0,
            );
        }
        Ok([expected, actual])
    }

    fn compare_local_shapes(
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        proof: &mut regions::Proof,
        [actual, expected]: [Shape<TypeId>; 2],
    ) -> Result<()> {
        // The callable wrappers are local to this check. Keep the opened
        // comparison types and release any temporary bound forms.
        let checkpoint = checker.typed.types.checkpoint();
        let expected = checker.typed.types.intern(expected);
        let actual = checker.typed.types.intern(actual);
        let result = Self::compare_shape(checker, terms, actual, expected).map_err(|failure| {
            let types = &checker.typed.types;
            let projected =
                types.contains_projection(actual) || types.contains_projection(expected);
            Self::signature_error(checker, source, failure, projected)
        });
        if result.is_ok() {
            Self::compare_regions(checker, source, proof, actual, expected);
            proof.forget_signature_summary(expected);
        }
        checker.typed.types.rewind(checkpoint);
        terms.reset();
        result
    }

    fn retain_family_comparison(
        &mut self,
        checker: &mut Checker<'_>,
        expected: TypeId,
        actual: TypeId,
    ) -> FactResult<()> {
        let types = &mut checker.typed.types;
        let expected = types.get(expected);
        let Shape::Function { binders, .. } = expected else {
            unreachable!()
        };
        let Shape::Function {
            result,
            binders: actual_binders,
            ..
        } = types.get(actual)
        else {
            unreachable!();
        };
        // Form both views of the declared projection before using its
        // normalized result. The override's output has an independent opening.
        retain_comparison_types(
            &mut self.substitutions,
            &mut self.opened_regions,
            types,
            [expected, expected],
            0,
        );
        let first = NonZeroU32::MIN
            .checked_add(binders)
            .ok_or(Missing("family comparison base"))?;
        first
            .checked_add(actual_binders)
            .ok_or(Missing("family comparison range"))?;
        self.substitutions
            .rewrite(types, result, 0, &|region, depth| {
                if let Region::Bound {
                    depth: binder,
                    index,
                } = region
                    && depth == binder
                    && index < actual_binders
                    && let Some(slot) = first.checked_add(index)
                {
                    Region::Pending(slot)
                } else {
                    region
                }
            });
        Ok(())
    }

    fn start_proof(
        &mut self,
        checker: &mut Checker<'_>,
        implementation: Implementation,
        method: Dispatch,
        source: Site,
        proof: &mut regions::Proof,
        universals: u32,
    ) -> Result<()> {
        proof.start(universals, 0, &[]);
        self.assumptions.clear();
        self.assumptions
            .extend(checker, implementation.owner, source)?;
        let selected = &mut self.selected_promises;
        selected.shadowed = false;
        if !selected.clauses.is_empty() {
            selected.shadowed = !self.assumptions.contains(implementation.application);
        }
        self.assumptions
            .extend_predicates(checker, source, &self.promises)?;
        let selected = &mut self.selected_promises;
        if !selected.clauses.is_empty() {
            selected.shadowed &= self.assumptions.contains(implementation.application);
            if !selected.shadowed {
                for (&(site, clause), &index) in selected.clauses.iter().zip(&selected.sources) {
                    if let Predicate::ProjectionEq(left, result) = clause
                        && let Predicate::ProjectionEq(written, original) = self.promises[index].1
                        && left == written
                        && !checker.has_erased_binder(site)
                    {
                        self.assumptions
                            .select_equation_result(left, original, result);
                    }
                }
                self.assumptions
                    .extend_predicates(checker, source, &selected.clauses)?;
            }
        }
        for &(site, predicate) in &self.assumptions.implied {
            proof.predicate(&checker.typed, predicate, true, site);
        }
        proof.well_formed(
            &checker.typed,
            implementation.application.subject,
            true,
            source,
        );
        for &argument in checker
            .typed
            .types
            .arguments
            .get(implementation.application.arguments)
        {
            if let Argument::Type(ty) = argument
                && let Some(ty) = ty.concrete()
            {
                proof.well_formed(&checker.typed, ty, true, source);
            }
        }
        for &ty in checker
            .typed
            .types
            .lists
            .get(checker.typed.associated.method_inputs(method.selected))
        {
            proof.well_formed(&checker.typed, ty, true, source);
        }
        Ok(())
    }

    fn normalize_comparison(
        &mut self,
        checker: &mut Checker<'_>,
        implementation: Implementation,
        source: Site,
        roots: &mut [TypeId],
        (solver, proof): (&mut TraitProof, &mut regions::Proof),
    ) -> Result<()> {
        // Course PA21 keeps projected owner premises out of method conformance
        // when the trait method adds its own clauses (`cond-method-bound`).
        // Hosted/source-sysroot builds carry the impl header's full premises.
        let restricted = (checker.for_lowir || checker.inspect_generics)
            && !checker.graph.has_source_sysroot()
            && !self.promises.is_empty()
            && checker
                .owner_predicates(implementation.owner)
                .iter()
                .any(|&(_, predicate)| {
                    super::proof::projected_trait_premise(&checker.typed, predicate)
                });
        let assumptions = if restricted {
            // The member's clauses supply its own projection premises.
            // Rebuild the header view with ordinary traits and equations.
            let comparison = self.comparison_header.get_or_insert_with(Box::default);
            comparison.clear();
            comparison.extend_method_comparison_header(checker, implementation.owner, source)?;
            comparison.extend_predicates(checker, source, &self.promises)?;
            // A qualified occurrence of this impl's associated type uses
            // the same selected definition as the trait's signature. Its
            // equation does not require a second search for the impl.
            let Application {
                definition,
                subject,
                lifetimes,
                arguments,
            } = implementation.application;
            for &(member, argument) in &self.declared_arguments {
                if checker.graph.def(member).kind == crate::names::Kind::Alias
                    && checker.typed.types.declaring_trait(member) == definition
                    && let Argument::Type(result) = argument
                {
                    let projection = checker
                        .typed
                        .types
                        .intern(Shape::Projection(member, subject, lifetimes, arguments));
                    comparison.record_equation(projection, result.resolved_type()?);
                }
            }
            comparison
        } else {
            &self.assumptions
        };
        solver.normalize_conformance_results(
            checker,
            source,
            assumptions,
            roots,
            (proof, restricted, 0),
            self.comparison_types.get_or_insert_with(Box::default),
        )
    }

    fn retain_comparison_result_scope(
        &mut self,
        checker: &mut Checker<'_>,
        signature: TypeId,
        owner: DefId,
        universals: u32,
    ) {
        let types = &checker.typed.types;
        let Shape::Function {
            parameters, result, ..
        } = types.get(signature)
        else {
            unreachable!();
        };
        let Some((member, application)) = checker.signature_outlives_projection(result) else {
            return;
        };
        if !types.lists.get(parameters).contains(&result)
            || application.lifetimes == List::EMPTY
            || application.definition == owner
            || !matches!(types.get(application.subject), Shape::Parameter(..))
        {
            return;
        }
        self.opened_regions.clear();
        self.opened_regions.extend(
            self.expected_regions
                .iter()
                .map(|&region| region.signature_alias(0, universals)),
        );
        self.substitutions.reset();
        let opened = application.substitute_regions(
            &mut checker.typed.types,
            &mut self.substitutions,
            &regions::substitute::Substitution {
                arguments: &self.opened_regions,
                captures: &[],
                remove_binder: false,
            },
        );
        checker.retain_formal_result_scope(member, opened);
    }

    fn compare_shape(
        checker: &Checker<'_>,
        terms: &mut Terms,
        actual: TypeId,
        expected: TypeId,
    ) -> std::result::Result<(), Failure> {
        terms.reset();
        terms.relate(
            &checker.typed.types,
            actual.into(),
            expected.into(),
            Relation::MethodSignature,
            true,
        )
    }

    fn compare_signature_shapes(
        checker: &mut Checker<'_>,
        source: Site,
        terms: &mut Terms,
        (mut signatures, language_hook): ([TypeId; 2], bool),
        scoped: impl FnOnce(&mut Checker<'_>, &mut [TypeId]) -> Result<()>,
    ) -> Result<[TypeId; 2]> {
        let [actual, expected] = signatures;
        if let Err(failure) = Self::compare_shape(checker, terms, actual, expected) {
            let types = &checker.typed.types;
            if !matches!(failure, Failure::Mismatch | Failure::FamilyLifetimeIdentity)
                || !signatures
                    .iter()
                    .copied()
                    .any(|ty| types.contains_projection(ty))
            {
                return Err(Self::signature_error(checker, source, failure, false));
            }
            // Substituting impl Self can close a projection of a
            // supertrait. Compare the types after proving its selection.
            checker.normalize_closed_result_graph(
                source,
                &mut signatures,
                None,
                projections::MISSING_IMPLEMENTATION,
            )?;
            if let Err(failure) = Self::compare_shape(checker, terms, signatures[0], signatures[1])
            {
                if !matches!(failure, Failure::Mismatch | Failure::FamilyLifetimeIdentity) {
                    return Err(Self::signature_error(checker, source, failure, true));
                }
                let previous = signatures;
                scoped(checker, &mut signatures)?;
                Self::compare_shape(checker, terms, signatures[0], signatures[1]).map_err(
                    |failure| {
                        Self::signature_error(
                            checker,
                            source,
                            failure,
                            !language_hook && previous == signatures,
                        )
                    },
                )?;
            }
        }
        Ok(signatures)
    }

    fn signature_error(
        checker: &Checker<'_>,
        source: Site,
        failure: Failure,
        projected: bool,
    ) -> ExpansionError {
        let message = if projected && failure == Failure::Mismatch {
            PROJECTED_SIGNATURE
        } else {
            failure.message()
        };
        checker.error(source, message)
    }

    fn compare_regions(
        checker: &Checker<'_>,
        source: Site,
        proof: &mut regions::Proof,
        actual: TypeId,
        expected: TypeId,
    ) {
        proof.well_formed(&checker.typed, expected, true, source);
        proof.compare_method_signature(&checker.typed, actual, expected, source);
    }

    fn check_requirements(
        &mut self,
        checker: &mut Checker<'_>,
        implementation: Implementation,
        method: Dispatch,
        source: Site,
        (trait_proof, terms, proof): (&mut TraitProof, &mut Terms, &mut regions::Proof),
    ) -> Result<()> {
        if checker.for_lowir && checker.graph.has_source_sysroot() {
            self.normalize_promises(checker, source, trait_proof, proof)?;
        }
        Self::requirements(
            checker,
            implementation,
            method,
            source,
            (trait_proof, terms, proof),
            (
                &self.assumptions,
                Promised {
                    written: &self.promises,
                    selected: &self.selected_promises,
                },
                &self.actual_regions,
                &self.selected_arguments,
            ),
            (
                &mut self.selected_region_indices,
                &mut self.matched_lifetimes,
            ),
        )?;
        proof
            .check(checker.graph, source)
            .map_err(|_| checker.error(source, LIFETIME))
    }

    fn normalize_promises(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        solver: &mut TraitProof,
        proof: &mut regions::Proof,
    ) -> Result<()> {
        for &(site, promised) in &self.promises {
            // The impl can inherit an associated result from a different
            // trait. Select it in the same scope as the method comparison.
            let (predicate, regions) = match promised {
                Predicate::ForAll(id) => {
                    let clause = checker.typed.quantified(id);
                    (clause.predicate, Some(clause.regions))
                }
                _ => (promised, None),
            };
            let nesting = u32::from(regions.is_some());
            let mut normalize = |checker: &mut Checker<'_>, roots: &mut [TypeId]| {
                if !roots
                    .iter()
                    .any(|&ty| checker.typed.types.contains_projection(ty))
                {
                    return Ok(());
                }
                let graph = self.comparison_types.get_or_insert_with(Box::default);
                checker.normalize_closed_result_graph_with(
                    source,
                    roots,
                    None,
                    projections::MISSING_IMPLEMENTATION,
                    graph,
                )?;
                if roots
                    .iter()
                    .any(|&ty| checker.typed.types.contains_projection(ty))
                {
                    solver.normalize_conformance_results(
                        checker,
                        source,
                        &self.assumptions,
                        roots,
                        (proof, false, nesting),
                        graph,
                    )?;
                }
                Ok(())
            };
            let normalized = match predicate {
                Predicate::Trait(goal) if goal.contains_projection(&checker.typed.types) => {
                    Predicate::Trait(goal.normalize_type_inputs(checker, normalize)?)
                }
                Predicate::ProjectionEq(left, right) => {
                    let Shape::Projection(member, _, _, inputs) = checker.typed.types.get(left)
                    else {
                        continue;
                    };
                    let (_, goal) = checker.projection_goal(left);
                    let applied = if goal.contains_projection(&checker.typed.types) {
                        goal.normalize_type_inputs(checker, &mut normalize)?
                    } else {
                        goal
                    };
                    // Normalizing only the right side of an existing
                    // equality would register a second, apparently
                    // conflicting result for the same left side. Its
                    // original result is already normalized on demand.
                    if applied == goal
                        && regions.is_none()
                        && self.assumptions.equation_result(&checker.typed.types, left)
                            == Some(right)
                    {
                        continue;
                    }
                    let mut result = [right];
                    normalize(checker, &mut result)?;
                    let left = if applied == goal {
                        left
                    } else {
                        let types = &mut checker.typed.types;
                        let family = types.arguments.family_arguments(inputs);
                        let arguments = types.arguments.with_family(applied.arguments, family);
                        types.intern(Shape::Projection(
                            member,
                            applied.subject,
                            applied.lifetimes,
                            arguments,
                        ))
                    };
                    Predicate::ProjectionEq(left, result[0])
                }
                _ => continue,
            };
            if normalized != predicate {
                let normalized = regions.map_or(normalized, |regions| {
                    checker
                        .typed
                        .intern_quantified(regions::quantified::Clause {
                            regions,
                            predicate: normalized,
                        })
                });
                self.assumptions
                    .extend_predicates(checker, source, &[(site, normalized)])?;
            }
        }
        Ok(())
    }

    fn retain_written_source_signature(
        environment: &mut TypeEnvironment<'_, '_, '_>,
        [expected, actual]: [TypeId; 2],
        universals: u32,
        (substitute, opened, scratch): (
            &mut regions::substitute::Substituter,
            &mut Vec<Region>,
            &mut super::super::generics::substitute::Scratch,
        ),
    ) -> Result<()> {
        opened.clear();
        let Shape::Function { binders, .. } = environment.checker.typed.types.get(expected) else {
            unreachable!()
        };
        opened.extend(
            (universals..universals + binders).map(|index| Region::Bound { depth: 0, index }),
        );
        environment
            .type_substitution()
            .open_call(expected, opened, (false, false), scratch)?;
        if universals == 0 && binders != 0 {
            opened.clear();
            opened.extend(Region::first_pending(binders));
            environment
                .type_substitution()
                .open_call(expected, opened, (false, false), scratch)?;
        } else if universals != 0 {
            let types = &mut environment.checker.typed.types;
            let actual = types.get(actual);
            substitute.reset();
            substitute.map_signature(
                types,
                actual,
                0,
                &|region, depth| {
                    if let Region::Bound {
                        depth: binder,
                        index,
                    } = region
                        && binder == depth
                        && let Some(offset) = index.checked_sub(universals)
                        && let Some(slot) = NonZeroU32::MIN.checked_add(offset)
                    {
                        Region::Pending(slot)
                    } else {
                        region
                    }
                },
                regions::substitute::SignatureOrder::Inputs,
            );
        }
        Ok(())
    }

    fn method_regions(
        &mut self,
        checker: &Checker<'_>,
        method: Dispatch,
        source: Site,
        implementation: Implementation,
    ) -> Result<u32> {
        let impl_binders = implementation.universals;
        let captures = checker
            .typed
            .types
            .region_lists
            .get(implementation.application.lifetimes);
        let expected = checker.method_early(method.declaration, u32::try_from(captures.len())?);
        let actual = checker.method_early(method.selected, impl_binders);
        if expected.len() != actual.len() {
            return Err(checker.error(
                source,
                "implementation method early lifetime parameters disagree with trait",
            ));
        }
        let rigid = |index| Region::Bound { depth: 0, index };
        let selected: Vec<_> = (0..impl_binders).map(rigid).collect();
        let shared = (impl_binders..impl_binders + u32::try_from(actual.len())?).map(rigid);
        method_regions(
            checker,
            method.declaration,
            captures,
            expected,
            shared.clone(),
            &mut self.expected_regions,
        )?;
        method_regions(
            checker,
            method.selected,
            &selected,
            actual,
            shared,
            &mut self.actual_regions,
        )?;
        Ok(impl_binders + u32::try_from(actual.len())?)
    }

    fn rigid_parameters(
        &mut self,
        checker: &mut Checker<'_>,
        method: Dispatch,
        source: Site,
    ) -> Result<()> {
        let expected_anonymous = checker.generics.anonymous_parameters(method.declaration);
        let actual_anonymous = checker.generics.anonymous_parameters(method.selected);
        if expected_anonymous.len() != actual_anonymous.len() {
            return Err(checker.error(
                source,
                "implementation method anonymous parameters disagree with trait",
            ));
        }
        let expected = checker.generics.range(method.declaration);
        let actual = checker.generics.range(method.selected);
        if expected.len() != actual.len() {
            return Err(checker.error(
                source,
                "implementation method generic parameter arity mismatch",
            ));
        }
        self.declared_arguments.clear();
        self.selected_arguments.clear();
        for ((expected, actual), argument) in expected
            .zip(actual)
            .zip(checker.rigid_arguments(method.declaration)?)
        {
            let expected = checker.generics.parameters[expected];
            let actual = checker.generics.parameters[actual];
            if std::mem::discriminant(&expected.kind) != std::mem::discriminant(&actual.kind)
                || matches!(expected.kind, GenericKind::Const)
                    && checker.const_parameter_type(expected.def)?
                        != checker.const_parameter_type(actual.def)?
            {
                return Err(checker.error(source, "invalid or duplicate parameter substitution"));
            }
            self.declared_arguments.push((expected.def, argument));
            self.selected_arguments.push((actual.def, argument));
        }
        Ok(())
    }

    fn selected_type_substitution<'a>(
        arguments: &'a [(DefId, Argument)],
        checker: &'a mut Checker<'_>,
        terms: &'a mut Terms,
        source: Site,
    ) -> Substitute<'a, impl Fn(DefId) -> Option<Argument>> {
        Substitute::new(
            &mut checker.typed.types,
            terms,
            checker.graph,
            source,
            move |def| {
                arguments
                    .iter()
                    .find_map(|&(parameter, argument)| (parameter == def).then_some(argument))
            },
        )
    }

    fn requirements(
        checker: &mut Checker<'_>,
        implementation: Implementation,
        method: Dispatch,
        source: Site,
        (solver, terms, proof): (&mut TraitProof, &mut Terms, &mut regions::Proof),
        (assumptions, promised, actual_regions, selected_arguments): (
            &Assumptions,
            Promised<'_>,
            &[Region],
            &Bindings,
        ),
        (region_indices, matched_lifetimes): (&mut Vec<u32>, &mut Vec<Region>),
    ) -> Result<()> {
        let declared = checker.generics.range(method.declaration);
        for ((expected, actual), &(_, argument)) in declared
            .zip(checker.generics.range(method.selected))
            .zip(selected_arguments)
        {
            let parameter = checker.generics.parameters[actual];
            let corresponding = checker.generics.parameters[expected];
            if parameter.sized
                && !corresponding.sized
                && let Argument::Type(ty) = argument
            {
                proof.predicate(
                    &checker.typed,
                    Predicate::Capability(
                        ty.resolved_type()?,
                        regions::Capability::Sized,
                        regions::CapabilityCause::Argument,
                    ),
                    false,
                    source,
                );
            }
        }
        let inherited = checker.owner_predicates(implementation.owner).len();
        let requirements = checker.owner_predicates(method.selected);
        let count = requirements.len() - inherited;
        let mut env = TypeEnvironment::new(
            checker,
            source,
            (implementation.owner, implementation.application.subject),
            implementation.owner,
            actual_regions,
            &[],
        );
        env.extra = selected_arguments;
        region_indices.clear();
        let shadowed = promised.selected.shadowed;
        for index in 0..count {
            let (site, predicate) = env.checker.owner_predicates(method.selected)[index];
            let instantiated = env.predicate(predicate)?;
            if let Predicate::Trait(goal) = instantiated {
                let mut evidence = solver.check_application(
                    env.checker,
                    source,
                    terms,
                    assumptions,
                    goal,
                    proof,
                )?;
                let mut goal = goal;
                if evidence.is_none()
                    && !shadowed
                    && let Some(Predicate::Trait(spelled)) = env.checker.own_member_spelling(
                        implementation,
                        (source, Some(assumptions)),
                        instantiated,
                    )?
                {
                    goal = spelled;
                    evidence = solver.check_application(
                        env.checker,
                        source,
                        terms,
                        assumptions,
                        goal,
                        proof,
                    )?;
                }
                let Some(evidence) = evidence else {
                    if shadowed
                        && Self::written_promise(
                            env.checker,
                            implementation,
                            (source, site),
                            instantiated,
                            promised,
                        )?
                    {
                        continue;
                    }
                    return Err(env.checker.error(source, STRONGER));
                };
                if env.checker.listing.semantics
                    && let Evidence::Assumed(promise) = evidence
                    && goal.lifetimes != promise.lifetimes
                {
                    Self::retain_matched_lifetimes(
                        env.checker,
                        (method.selected, index),
                        promise.lifetimes,
                        actual_regions,
                        (region_indices, matched_lifetimes),
                    )?;
                }
            } else if let Predicate::ProjectionEq(left, right) = instantiated {
                let mut proved = solver.prove_projection_equality(
                    env.checker,
                    source,
                    assumptions,
                    (left, right),
                    proof,
                )?;
                if !proved
                    && !shadowed
                    && let Some(Predicate::ProjectionEq(left, right)) =
                        env.checker.own_member_spelling(
                            implementation,
                            (source, Some(assumptions)),
                            instantiated,
                        )?
                {
                    proved = solver.prove_projection_equality(
                        env.checker,
                        source,
                        assumptions,
                        (left, right),
                        proof,
                    )?;
                }
                if !proved && shadowed {
                    proved = Self::written_promise(
                        env.checker,
                        implementation,
                        (source, site),
                        instantiated,
                        promised,
                    )?;
                }
                if !proved {
                    return Err(env.checker.error(source, STRONGER));
                }
            } else if let Predicate::ForAll(id) = instantiated
                && env.checker.for_lowir
                && env.checker.graph.has_source_sysroot()
            {
                let clause = env.checker.typed.quantified(id);
                if !solver.prove_quantified_requirement(
                    env.checker,
                    source,
                    terms,
                    assumptions,
                    clause,
                    proof,
                )? {
                    return Err(env.checker.error(source, STRONGER));
                }
            } else if !matches!(instantiated, Predicate::Capability(ty, cap, _) if cap.holds(&env.checker.typed.types, ty))
            {
                proof.predicate(&env.checker.typed, instantiated, false, source);
            }
        }
        proof
            .prove_header_capabilities(&env.checker.typed, env.checker.graph, source)
            .map_err(|_| env.checker.error(source, STRONGER))
    }

    // Under a shadowing promise the implementation's clause reads as the
    // promise only if they agree once the members are substituted and the
    // clause names each member as `Self::Member` where the promise does.
    fn written_promise(
        checker: &mut Checker<'_>,
        implementation: Implementation,
        (method, site): (Site, Site),
        requirement: Predicate,
        promised: Promised<'_>,
    ) -> Result<bool> {
        let requirement = checker
            .own_member_spelling(implementation, (method, None), requirement)?
            .unwrap_or(requirement);
        let subject = implementation.application.subject;
        let selected = promised.selected;
        for (&(_, clause), &index) in selected.clauses.iter().zip(&selected.sources) {
            if clause != requirement {
                continue;
            }
            let (_, promise) = promised.written[index];
            let mut written = true;
            for &member in &selected.members {
                let mut occurrences = 0;
                checker.typed.predicate_type_roots(promise, |ty| {
                    occurrences += member_occurrences(&checker.typed.types, ty, (member, subject));
                })?;
                written &= occurrences
                    == checker.written_own_member((method, site), (implementation.owner, member));
            }
            if written {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn retain_matched_lifetimes(
        checker: &mut Checker<'_>,
        predicate: (DefId, usize),
        matched: List,
        opened: &[Region],
        (indices, lifetimes): (&mut Vec<u32>, &mut Vec<Region>),
    ) -> FactResult<()> {
        // The conformance proof relates the selected assumption to the
        // override's requirement in both directions. Express the matched
        // application in the override's own binder if every slot maps back.
        if indices.is_empty() {
            indices.resize(opened.len(), u32::MAX);
            for (position, &region) in opened.iter().enumerate() {
                if let Region::Bound { depth: 0, index } = region {
                    indices[index as usize] = crate::source::output_index(position)?;
                }
            }
        }
        let types = &mut checker.typed.types;
        lifetimes.clear();
        for &region in types.region_lists.get(matched) {
            lifetimes.push(match region {
                Region::Static => region,
                Region::Bound { depth: 0, index } => match indices.get(index as usize) {
                    Some(&index) if index != u32::MAX => Region::Bound { depth: 0, index },
                    _ => return Ok(()),
                },
                _ => return Ok(()),
            });
        }
        let lifetimes = types.region_lists.intern(lifetimes);
        checker
            .typed
            .traits
            .conformed_lifetimes
            .get_or_insert_with(Box::default)
            .insert(predicate, lifetimes);
        Ok(())
    }
}

impl Checker<'_> {
    fn method_early(&self, method: DefId, captures: u32) -> &[regions::EarlyParameter] {
        self.typed
            .contracts
            .signatures
            .get(&method)
            .map_or(&[], |contract| &contract.early[captures as usize..])
    }
}

fn signature(checker: &Checker<'_>, method: DefId) -> FactResult<TypeId> {
    let Shape::Item(_, signature, ..) = checker
        .typed
        .types
        .get(checker.typed.definitions[method.index()].ok_or(Missing("method type"))?)
    else {
        unreachable!()
    };
    Ok(signature)
}

fn method_regions(
    checker: &Checker<'_>,
    method: DefId,
    captures: &[Region],
    early: &[regions::EarlyParameter],
    shared: impl Iterator<Item = Region>,
    regions: &mut Vec<Region>,
) -> FactResult<()> {
    let Shape::Function { binders, .. } = checker.typed.types.get(signature(checker, method)?)
    else {
        unreachable!()
    };
    regions.clear();
    regions.resize(binders as usize, Region::Erased);
    regions[..captures.len()].copy_from_slice(captures);
    for (parameter, region) in early.iter().zip(shared) {
        regions[parameter.index as usize] = region;
    }
    Ok(())
}

fn open_signature(
    substitutions: &mut regions::substitute::Substituter,
    types: &mut Types,
    signature: TypeId,
    arguments: &[Region],
    opened: &mut Vec<Region>,
) -> TypeId {
    let Some((late, arguments)) = signature_arguments(arguments, opened) else {
        return signature;
    };
    substitutions.signature(
        types,
        signature,
        late,
        &regions::substitute::Substitution {
            arguments,
            captures: &[],
            remove_binder: false,
        },
    )
}

fn signature_arguments<'a>(
    arguments: &[Region],
    opened: &'a mut Vec<Region>,
) -> Option<(u32, &'a [Region])> {
    if arguments.iter().all(|region| *region == Region::Erased) {
        return None;
    }
    let mut late = 0;
    opened.clear();
    opened.extend(arguments.iter().map(|&region| {
        if region == Region::Erased {
            let index = late;
            late += 1;
            Region::Bound { depth: 0, index }
        } else {
            regions::substitute::shift(region, 1)
        }
    }));
    Some((late, opened))
}

fn retain_comparison_types(
    substitutions: &mut regions::substitute::Substituter,
    opened: &mut Vec<Region>,
    types: &mut Types,
    [expected, actual]: [Shape<TypeId>; 2],
    universals: u32,
) {
    retain_comparison_types_with_projection(
        substitutions,
        opened,
        types,
        [expected, actual],
        (universals, None),
    );
}

fn retain_comparison_types_with_projection(
    substitutions: &mut regions::substitute::Substituter,
    opened: &mut Vec<Region>,
    types: &mut Types,
    [expected, actual]: [Shape<TypeId>; 2],
    (universals, written): (u32, Option<TypeId>),
) {
    // The declaration supplies rigid lifetimes and the override supplies
    // inference slots. Both environments are local to the comparison.
    let mut structural = None;
    for (signature, rigid) in [(expected, true), (actual, false)] {
        let Shape::Function {
            binders,
            parameters,
            result,
            ..
        } = signature
        else {
            unreachable!()
        };
        if binders == 0
            && !types.has_regions(result)
            && types
                .lists
                .get(parameters)
                .iter()
                .all(|&ty| !types.has_regions(ty))
        {
            continue;
        }
        opened.clear();
        if rigid {
            opened.extend((0..binders).map(|index| Region::Bound {
                depth: 0,
                index: universals + index,
            }));
        } else {
            opened.extend(Region::first_pending(binders));
        }
        let env = regions::substitute::Substitution {
            arguments: opened,
            captures: &[],
            remove_binder: true,
        };
        let shape = substitutions.map_signature_shape(
            types,
            signature,
            0,
            &|region, depth| env.region(region, depth),
            regions::substitute::SignatureOrder::Inputs,
        );
        let viewed = if let Some(written) = written.filter(|_| rigid) {
            structural = Some(shape);
            let Shape::Function {
                binders,
                parameters,
                unsafe_,
                abi,
                variadic,
                ..
            } = shape
            else {
                unreachable!()
            };
            Shape::Function {
                binders,
                parameters,
                result: written,
                unsafe_,
                abi,
                variadic,
            }
        } else {
            shape
        };
        types.intern(viewed);
    }
    if let Some(shape) = structural {
        types.intern(shape);
    }
}
