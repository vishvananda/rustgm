//! Source application identities used by constant inspection.

use super::super::declarations::generics::NominalApplications;
use super::super::declarations::traits::Application;
use super::super::declarations::traits::constants::{ConstantDispatch, ConstantUse};
use super::super::regions::Predicate;
use super::{
    Checker, DefId, Graph, HashMap, HashSet, Shape, Site, TypeId, TypedCrate, Types, store,
};
use crate::names::types::FactResult;
use crate::source::Missing;
use store::List;

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
enum Scope {
    Declaration,
    ConstructorBinder,
    Caller(Site),
    Initializer(Site),
    Computation(Site),
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
enum LifetimeScope {
    Declaration,
    ProjectionRequest,
    ProjectionSelection,
    BodyResult(Site, TypeId),
    BodyPremise(Site, Application),
    Computation(Site, ConstantUse, ComputationView),
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
enum ComputationView {
    CallerSelection,
    AppliedPremise,
    PremiseEvidence,
    CalleeSelection,
    ResultContract(TypeId),
    InitializerContract(TypeId),
    ResultStorage(TypeId),
    InitializerStorage(TypeId),
    DependencySelection,
    DependencyArguments,
}

#[derive(Default)]
pub(in crate::names::types) struct Arguments {
    bundles: HashMap<(List, List, Scope), u32>,
    written: HashMap<(ConstantUse, Site), u32>,
    computed: HashMap<(ConstantUse, Site), u32>,
    lifetime_count: u32,
    lifetimes: HashMap<(List, LifetimeScope), u32>,
    dependencies: HashMap<(ConstantUse, Site), u32>,
    projection_work: Option<Box<ProjectionWork>>,
}

#[derive(Default)]
struct ProjectionWork {
    walk: NominalApplications,
    declarations: Vec<(TypeId, List)>,
    expressions: Vec<(TypeId, List)>,
}

impl Arguments {
    pub(in crate::names::types) fn declarations(crate_data: &TypedCrate, graph: &Graph) -> Self {
        let types = &crate_data.types;
        let mut result = Self::default();
        let mut traits: Vec<_> = crate_data.traits.identities.values().copied().collect();
        traits.sort_unstable_by_key(|application| application.definition);
        for application in traits {
            if application.arguments == List::EMPTY {
                result.lifetime(application.lifetimes, LifetimeScope::Declaration);
            }
        }
        let mut erased_lifetimes = HashSet::default();
        for implementation in &crate_data.traits.implementations {
            let header = implementation.application;
            if header.arguments == List::EMPTY
                && header.lifetimes != List::EMPTY
                && erased_lifetimes.insert(types.region_lists.get(header.lifetimes).len())
            {
                // Candidate indexing compares the lifetime-erased head.
                result.lifetime_count += 1;
            }
        }
        for &shape in &types.shapes {
            let (regions, arguments) = match shape {
                Shape::Aggregate(_, _, regions, arguments)
                | Shape::Projection(_, _, regions, arguments)
                | Shape::Opaque(_, _, regions, arguments) => (regions, arguments),
                Shape::Item(def, signature, arguments, regions) => {
                    if graph.def(def).kind == crate::names::Kind::Constructor {
                        result.constructor(types, signature);
                    }
                    (regions, arguments)
                }
                _ => continue,
            };
            result.bundle(regions, arguments, Scope::Declaration);
            if let Shape::Projection(_, subject, _, _) = shape
                && !types.has_parameters(subject)
                && arguments == List::EMPTY
                && regions != List::EMPTY
            {
                // Independent declarations open the same positional slots.
                // The pure argument lists are shared across their subjects.
                result.lifetime(regions, LifetimeScope::ProjectionRequest);
                result.lifetime(regions, LifetimeScope::ProjectionSelection);
            }
        }
        result
    }

    fn constructor(&mut self, types: &Types, signature: TypeId) {
        if let Shape::Function {
            binders, result, ..
        } = types.get(signature)
            && binders != 0
            && let Shape::Aggregate(_, _, regions, arguments) = types.get(result)
        {
            // The constructor result enters beneath the callable binder.
            // Its bound arguments have another application identity there.
            self.bundle(regions, arguments, Scope::ConstructorBinder);
        }
    }

    pub(super) fn count(&self) -> u32 {
        crate::arena_index::offset(self.bundles.len())
    }

    pub(super) fn lifetime_count(&self) -> u32 {
        self.lifetime_count
    }

    fn lifetime(&mut self, list: List, scope: LifetimeScope) -> u32 {
        if list == List::EMPTY {
            return 0;
        }
        *self.lifetimes.entry((list, scope)).or_insert_with(|| {
            self.lifetime_count += 1;
            assert!(
                self.lifetime_count < 1 << 31,
                "associated lifetime arena exhausted"
            );
            self.lifetime_count
        })
    }

    fn bundle(&mut self, regions: List, arguments: List, scope: Scope) -> u32 {
        if arguments == List::EMPTY {
            return 0;
        }
        let next = self.count() + 1;
        assert!(next < 1 << 31, "associated argument arena exhausted");
        *self
            .bundles
            .entry((regions, arguments, scope))
            .or_insert((1 << 31) | next)
    }

    pub(in crate::names::types) fn capture(
        &mut self,
        body: Site,
        template: List,
        written: ConstantUse,
        selected: ConstantUse,
    ) {
        if written.lifetimes == List::EMPTY || written == selected {
            self.bundle(written.lifetimes, written.arguments, Scope::Declaration);
            return;
        }
        if written.arguments == List::EMPTY || self.written.contains_key(&(selected, body)) {
            return;
        }
        // The rigid owner enters the caller proof, the receiver supplies its
        // arguments, and the matched captures fix the member's application.
        let scope = Scope::Caller(body);
        self.bundle(written.lifetimes, template, scope);
        self.bundle(selected.lifetimes, selected.arguments, scope);
        let id = self.bundle(written.lifetimes, written.arguments, scope);
        self.written.insert((written, body), id);
        self.written.insert((selected, body), id);
    }

    pub(super) fn computation(
        &mut self,
        body: Site,
        initializer: Site,
        template: List,
        selected: ConstantUse,
    ) {
        if selected.arguments == List::EMPTY
            || selected.lifetimes == List::EMPTY
            || self.computed.contains_key(&(selected, body))
        {
            return;
        }
        // The initializer has its own generic environment. The transported
        // application then opens these captures inside that computation.
        self.bundle(
            selected.lifetimes,
            template,
            Scope::Initializer(initializer),
        );
        self.bundle(selected.lifetimes, selected.arguments, Scope::Declaration);
        let id = self.bundle(
            selected.lifetimes,
            selected.arguments,
            Scope::Computation(body),
        );
        self.computed.insert((selected, body), id);
    }

    pub(super) fn number(&self, selection: ConstantUse, body: Option<Site>) -> Option<u32> {
        if selection.arguments == List::EMPTY {
            return body.and_then(|body| self.dependencies.get(&(selection, body)).copied());
        }
        if let Some(body) = body {
            let key = (selection, body);
            if let Some(&id) = self.computed.get(&key).or_else(|| self.written.get(&key)) {
                return Some(id);
            }
        }
        self.bundles
            .get(&(selection.lifetimes, selection.arguments, Scope::Declaration))
            .copied()
    }
}

impl Checker<'_> {
    pub(in crate::names::types) fn publish_constant_result(
        &mut self,
        source: Site,
        owner: DefId,
        ty: TypeId,
    ) {
        let typed = &mut self.typed;
        let Some(publication) = &mut typed.constant_publication else {
            return;
        };
        if let Shape::Projection(_, _, lifetimes, List::EMPTY) = typed.types.get(ty) {
            publication.lifetime(lifetimes, LifetimeScope::BodyResult(source, ty));
        }
        if let Some(predicates) = typed.associated.predicates.get(&owner) {
            for &(_, predicate) in predicates {
                if let Predicate::Trait(goal) = predicate
                    && goal.arguments == List::EMPTY
                {
                    publication.lifetime(goal.lifetimes, LifetimeScope::BodyPremise(source, goal));
                }
            }
        }
    }

    pub(super) fn publish_constant_computation(
        &mut self,
        body: Site,
        selection: ConstantUse,
        dependency: ConstantDispatch,
    ) -> FactResult<()> {
        let typed = &mut self.typed;
        let Some(publication) = &mut typed.constant_publication else {
            return Ok(());
        };
        let Some(owner) = typed.traits.constant_owner(selection.declaration) else {
            return Ok(());
        };
        let Some(target) = typed.definitions[owner.self_def.index()] else {
            return Ok(());
        };
        let Shape::Aggregate(_, _, _, arguments) = typed.types.get(target) else {
            return Ok(());
        };
        let Ok(index) = typed
            .initializers
            .binary_search_by_key(&selection.declaration, |init| init.def)
        else {
            return Ok(());
        };
        let init = typed.initializers[index];
        publication.computation(body, init.value, arguments, selection);
        if dependency.selected.arguments == List::EMPTY
            && dependency.selected.lifetimes != List::EMPTY
            && dependency.implementation.is_some()
            && !publication
                .dependencies
                .contains_key(&(dependency.selected, body))
        {
            let operand = typed.facts[init.value.file.index()][init.value.node.index()];
            publication.projected_computation(
                &typed.types,
                (body, selection),
                dependency,
                (init.ty, operand),
            )?;
        }
        Ok(())
    }
}

impl Arguments {
    fn projected_computation(
        &mut self,
        types: &Types,
        (body, caller): (Site, ConstantUse),
        dependency: ConstantDispatch,
        (result, operand): (TypeId, Option<TypeId>),
    ) -> FactResult<()> {
        use ComputationView::{
            AppliedPremise, CalleeSelection, CallerSelection, DependencyArguments,
            DependencySelection, InitializerContract, InitializerStorage, PremiseEvidence,
            ResultContract, ResultStorage,
        };
        let implementation = dependency
            .implementation
            .ok_or(Missing("constant implementation"))?;
        let selected = dependency.selected;
        let caller_scope = |view| LifetimeScope::Computation(body, caller, view);
        let dependency_scope = |view| LifetimeScope::Computation(body, selected, view);

        // The dependency uses the selected body under its transported
        // premises. Keep the owner's captures and the paid trait inputs in
        // the scopes where they participate in selection.
        self.lifetime(caller.lifetimes, caller_scope(CallerSelection));
        self.lifetime(implementation.trait_lifetimes, caller_scope(AppliedPremise));
        self.lifetime(implementation.lifetimes, caller_scope(PremiseEvidence));
        self.lifetime(implementation.lifetimes, caller_scope(CalleeSelection));

        let mut work = self.projection_work.take().unwrap_or_default();
        work.declarations.clear();
        work.expressions.clear();
        Self::collect_lifetime_projections(types, result, &mut work.walk, &mut work.declarations);
        let expressions = if operand == Some(result) {
            &work.declarations
        } else {
            if let Some(operand) = operand {
                Self::collect_lifetime_projections(
                    types,
                    operand,
                    &mut work.walk,
                    &mut work.expressions,
                );
            }
            &work.expressions
        };
        // Declaration and expression projections keep their own roots in
        // the result contract and the instantiated initializer.
        for &(ty, lifetimes) in &work.declarations {
            self.lifetime(lifetimes, caller_scope(ResultContract(ty)));
        }
        for &(ty, lifetimes) in expressions {
            self.lifetime(lifetimes, caller_scope(InitializerContract(ty)));
        }
        for &(ty, lifetimes) in &work.declarations {
            self.lifetime(lifetimes, caller_scope(ResultStorage(ty)));
        }
        for &(ty, lifetimes) in expressions {
            self.lifetime(lifetimes, caller_scope(InitializerStorage(ty)));
        }
        self.lifetime(
            implementation.lifetimes,
            dependency_scope(DependencySelection),
        );
        let id = self.lifetime(selected.lifetimes, dependency_scope(DependencyArguments));
        self.dependencies.insert((selected, body), id);
        self.projection_work = Some(work);
        Ok(())
    }

    fn collect_lifetime_projections(
        types: &Types,
        root: TypeId,
        walk: &mut NominalApplications,
        output: &mut Vec<(TypeId, List)>,
    ) {
        if !types.contains_projection(root) {
            return;
        }
        walk.start([root]);
        while let Some((ty, _)) = walk.next_projection(types) {
            if let Shape::Projection(_, _, lifetimes, List::EMPTY) = types.get(ty)
                && lifetimes != List::EMPTY
            {
                output.push((ty, lifetimes));
            }
        }
    }
}
