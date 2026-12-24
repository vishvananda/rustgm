use super::generics::{Argument, substitute::Substitute};
use super::store::OpaqueId;
use super::{
    Abi, Annotation, Checker, Children, DefId, GenericKind, Graph, HashMap, ItemKind, List,
    Missing, Namespace, Predicate, Region, Result, Shape, Site, Syntax, Term, Terms, TypeFlavor,
    TypeId, UNIT, generics, instances, is_lifetime, path_argument_sites, regions, table_slot,
};
use crate::fasthash::HashSet;
use crate::names::types::FactResult;
use crate::names::{AnonymousTypeInputs, ModuleId, ScopeId};
use crate::names::{Definition, Kind};
use crate::source::output_index;
use std::num::NonZeroU32;
use std::ops::Range;

type CaptureIndices = Box<[Option<NonZeroU32>]>;

pub(in crate::names::types) const ASYNC_DROP_BACKEND: &str =
    "async drop requires compiler-generated future storage and poll glue";

#[derive(Default)]
pub(in crate::names::types) struct OpaqueReturns {
    pub(in crate::names::types) declarations: Vec<OpaqueReturn>,
    owners: HashMap<DefId, OwnerReturns>,
    imported: Option<Box<HashMap<(DefId, u32), OpaqueId>>>,
    quantified: Option<Box<HashMap<u32, QuantifiedGroups>>>,
    pub(in crate::names::types) overrides: HashMap<(DefId, u32), OpaqueOverride>,
    pub(in crate::names::types) has_trait_results: bool,
    pub(in crate::names::types) alias_body_results: Option<Box<HashMap<DefId, TypeId>>>,
}

pub(in crate::names::types) struct OpaqueOverride {
    pub(in crate::names::types) template: TypeId,
    pub(in crate::names::types) parent_regions: u32,
    pub(in crate::names::types) regions: List,
}

struct OwnerReturns {
    last: u32,
    compound_result: Option<TypeId>,
}

struct QuantifiedGroups {
    first: Range<u32>,
    rest: Vec<Range<u32>>,
}

pub(in crate::names::types) struct OpaqueReturn {
    pub(in crate::names::types) application: TypeId,
    pub(in crate::names::types) ordinal: u32,
    pub(in crate::names::types) parent: Option<DefId>,
    pub(in crate::names::types) source: Site,
    pub(in crate::names::types) bounds: Box<[(Site, Predicate)]>,
    pub(in crate::names::types) hidden: Option<TypeId>,
    pub(in crate::names::types) outlives: List,
    pub(in crate::names::types) trait_result: bool,
    pub(in crate::names::types) quantified_family: bool,
    previous: Option<NonZeroU32>,
    // Only declarations that omit lifetime slots need a map.
    pub(in crate::names::types) region_map: Option<Box<[Option<NonZeroU32>]>>,
}

impl crate::names::types::TypedCrate {
    // A sealed Shape::Opaque carries the index of its declaration.
    pub(in crate::names::types) fn opaque_by_id(&self, id: OpaqueId) -> &OpaqueReturn {
        let Some(table) = &self.opaque_returns else {
            unreachable!("opaque shape without its declaration table");
        };
        table.get(id)
    }

    pub(in crate::names::types) fn opaque_declaration(
        &self,
        id: OpaqueId,
    ) -> FactResult<&OpaqueReturn> {
        self.opaque_returns
            .as_ref()
            .and_then(|returns| returns.declarations.get(id.index as usize))
            .ok_or(Missing("opaque return declaration"))
    }
}

impl OpaqueReturns {
    pub(in crate::names::types) fn quantified_group(
        &self,
        id: OpaqueId,
        index: usize,
    ) -> FactResult<Range<usize>> {
        let groups = self
            .quantified
            .as_ref()
            .and_then(|groups| groups.get(&id.index))
            .ok_or(Missing("quantified return groups"))?;
        let group = if index == 0 {
            &groups.first
        } else {
            groups
                .rest
                .get(index - 1)
                .ok_or(Missing("quantified return group"))?
        };
        Ok(group.start as usize..group.end as usize)
    }

    pub(in crate::names::types) fn quantified_groups(
        &self,
        id: OpaqueId,
    ) -> impl Iterator<Item = &Range<u32>> + Clone {
        self.quantified
            .as_ref()
            .and_then(|groups| groups.get(&id.index))
            .into_iter()
            .flat_map(|groups| std::iter::once(&groups.first).chain(&groups.rest))
    }

    pub(in crate::names::types) fn record_quantified_group(
        &mut self,
        id: OpaqueId,
        group: Range<usize>,
    ) -> FactResult<()> {
        if !group.is_empty() {
            let group = output_index(group.start)?..output_index(group.end)?;
            self.quantified
                .get_or_insert_with(Box::default)
                .entry(id.index)
                .and_modify(|groups| groups.rest.push(group.clone()))
                .or_insert_with(|| QuantifiedGroups {
                    first: group,
                    rest: Vec::new(),
                });
        }
        Ok(())
    }

    fn reserve(&mut self, owner: DefId, mut declaration: OpaqueReturn) -> FactResult<OpaqueId> {
        self.has_trait_results |= declaration.trait_result;
        let index = output_index(self.declarations.len())?;
        let previous = self.owners.insert(
            owner,
            OwnerReturns {
                last: index,
                compound_result: None,
            },
        );
        declaration.previous = previous.and_then(|owner| NonZeroU32::new(owner.last + 1));
        self.declarations.push(declaration);
        Ok(OpaqueId { owner, index })
    }

    pub(in crate::names::types) fn reserve_imported(
        &mut self,
        owner: DefId,
        ordinal: u32,
        source: Site,
    ) -> FactResult<OpaqueId> {
        if let Some(&id) = self
            .imported
            .as_ref()
            .and_then(|entries| entries.get(&(owner, ordinal)))
        {
            return Ok(id);
        }
        let id = self.reserve(
            owner,
            OpaqueReturn {
                application: UNIT,
                ordinal,
                parent: None,
                source,
                bounds: Box::new([]),
                hidden: None,
                outlives: List::EMPTY,
                trait_result: false,
                quantified_family: false,
                previous: None,
                region_map: None,
            },
        )?;
        self.imported
            .get_or_insert_with(Box::default)
            .insert((owner, ordinal), id);
        Ok(id)
    }

    pub(in crate::names::types) fn indices(&self, owner: DefId) -> impl Iterator<Item = u32> + '_ {
        std::iter::successors(self.owners.get(&owner).map(|owner| owner.last), |&index| {
            self.declarations[index as usize]
                .previous
                .map(|index| index.get() - 1)
        })
    }

    pub(in crate::names::types) fn get(&self, id: OpaqueId) -> &OpaqueReturn {
        &self.declarations[id.index as usize]
    }

    pub(in crate::names::types) fn get_mut(&mut self, id: OpaqueId) -> &mut OpaqueReturn {
        &mut self.declarations[id.index as usize]
    }

    pub(in crate::names::types) fn contains_owner(&self, owner: DefId) -> bool {
        self.owners.contains_key(&owner)
    }

    pub(in crate::names::types) fn record_body_result(
        &mut self,
        owner: DefId,
        result: TypeId,
    ) -> FactResult<()> {
        self.owners
            .get_mut(&owner)
            .ok_or(Missing("opaque return owner"))?
            .compound_result = Some(result);
        Ok(())
    }

    pub(in crate::names::types) fn compound_result(&self, owner: DefId) -> Option<TypeId> {
        self.owners.get(&owner)?.compound_result
    }

    pub(in crate::names::types) fn body_result(&self, owner: DefId) -> Option<TypeId> {
        if let Some(&result) = self
            .alias_body_results
            .as_ref()
            .and_then(|bodies| bodies.get(&owner))
        {
            return Some(result);
        }
        let owner = self.owners.get(&owner)?;
        owner
            .compound_result
            .or(self.declarations[owner.last as usize].hidden)
    }

    pub(in crate::names::types) fn body_results(
        &self,
    ) -> impl Iterator<Item = (DefId, TypeId)> + '_ {
        self.owners
            .keys()
            .filter_map(|&owner| Some((owner, self.body_result(owner)?)))
    }
}

#[derive(Default)]
pub(in crate::names::types) struct HiddenSubstitution {
    pub(in crate::names::types) substitute: super::generics::substitute::Scratch,
    arguments: Vec<Argument>,
    regions: Vec<Region>,
}

impl Checker<'_> {
    // Inherent methods capture the impl's parameters before their own.
    // When all captures belong to one declaration, its argument slots
    // can be read directly even before a numeric capture is settled.
    pub(in crate::names::types) fn opaque_capture_owner(&self, id: OpaqueId) -> Option<DefId> {
        let declaration = self.typed.opaque_by_id(id);
        match declaration.parent {
            None => Some(id.owner),
            Some(parent)
                if !declaration.trait_result && self.generics.range(id.owner).is_empty() =>
            {
                Some(parent)
            }
            Some(_) => None,
        }
    }

    // Only a direct equality on the corresponding public bound can name
    // an opaque capture. A blanket implementation for a different input
    // of the same trait can have an unrelated associated result.
    pub(in crate::names::types) fn opaque_result_capture(
        &self,
        terms: &Terms,
        operand: Term,
        member: DefId,
        inputs: &[Argument],
        substitute: impl Fn(DefId) -> Option<Argument>,
    ) -> Option<Term> {
        let (output, owner, captures) =
            self.public_opaque_result(terms, operand, member, inputs, false, substitute)?;
        let types = &self.typed.types;
        let Shape::Parameter(parameter, _) = types.get(output) else {
            return None;
        };
        let captures = terms.item_arguments(types, terms.find_root(operand), captures);
        let Argument::Type(capture) = self.generics.argument(owner, captures, parameter)? else {
            return None;
        };
        Some(capture)
    }

    pub(in crate::names::types) fn public_opaque_result(
        &self,
        terms: &Terms,
        operand: Term,
        member: DefId,
        inputs: &[Argument],
        inferred: bool,
        substitute: impl Fn(DefId) -> Option<Argument>,
    ) -> Option<(TypeId, DefId, List)> {
        let types = &self.typed.types;
        let root = terms.find_root(operand);
        let Shape::Opaque(id, _, List::EMPTY, captures) = terms.shape(types, root)? else {
            return None;
        };
        let declaration = self.typed.opaque_by_id(id);
        let capture_owner = self.opaque_capture_owner(id)?;
        let parent = types.declaring_trait(member);
        let mut bound = None;
        let mut output = None;
        for &(_, clause) in &declaration.bounds {
            match clause {
                Predicate::Trait(goal)
                    if goal.definition == parent && goal.subject == declaration.application =>
                {
                    if bound.is_some() || goal.lifetimes != List::EMPTY {
                        return None;
                    }
                    bound = Some(goal.arguments);
                }
                Predicate::ProjectionEq(projection, result)
                    if let Shape::Projection(candidate, owner, List::EMPTY, arguments) =
                        types.get(projection)
                        && candidate == member
                        && owner == declaration.application =>
                {
                    if output.is_some() {
                        return None;
                    }
                    output = Some((arguments, result));
                }
                _ => {}
            }
        }
        let (arguments, output) = output?;
        if arguments != bound? {
            return None;
        }
        let declared = types.arguments.get(arguments);
        if inputs.len() != declared.len() {
            return None;
        }
        let values = terms.item_arguments(types, root, captures);
        let capture = |p| self.generics.argument(capture_owner, values, p);
        let parameter_of = |arg| {
            let Argument::Type(ty) = arg else {
                return None;
            };
            match types.get(ty.concrete()?) {
                Shape::Parameter(p, _) => Some(p),
                _ => None,
            }
        };
        for (&actual, &formal) in inputs.iter().zip(declared) {
            let actual = parameter_of(actual).and_then(&substitute).unwrap_or(actual);
            let binding = parameter_of(formal).and_then(capture);
            // In a shape preview, each direct parameter has already
            // matched this argument with TraitEqual. The two inputs can
            // still have distinct pending regions. An exact lookup, or
            // any non-parameter input, still needs the same term.
            if inferred
                && matches!(
                    (binding, actual),
                    (Some(Argument::Type(_)), Argument::Type(_))
                )
            {
                continue;
            }
            let formal = binding.unwrap_or(formal);
            match (actual, formal) {
                (Argument::Type(a), Argument::Type(b))
                    if terms.find_root(a) == terms.find_root(b) => {}
                _ => return None,
            }
        }
        Some((output, capture_owner, captures))
    }

    pub(in crate::names::types) fn instantiate_hidden_type(
        &mut self,
        site: Site,
        id: OpaqueId,
        (regions, arguments): (List, List),
        template: TypeId,
        (terms, scratch): (&mut Terms, &mut HiddenSubstitution),
        erase_pending: bool,
    ) -> Result<TypeId> {
        let declaration = self
            .typed
            .opaque_returns
            .as_ref()
            .ok_or(Missing("opaque return table"))?
            .get(id);
        let types = &mut self.typed.types;
        scratch.arguments.clear();
        scratch
            .arguments
            .extend_from_slice(types.arguments.get(arguments));
        scratch.regions.clear();
        scratch
            .regions
            .extend(declaration.iter_region_arguments(types.region_lists.get(regions)));
        let arguments = &scratch.arguments;
        let generics = &self.generics;
        let parent = declaration.parent;
        let parent_count = parent.map_or(0, |parent| generics.range(parent).len());
        let mut self_type = None;
        let (inherited, own) = if declaration.trait_result {
            let (own, remaining) = arguments.split_at(generics.range(id.owner).len());
            let (_, self_def) = self.typed.traits.method_traits[&id.owner];
            self_type = Some((self_def, remaining[parent_count]));
            (&remaining[..parent_count], own)
        } else {
            arguments.split_at(parent_count)
        };
        let selected = Substitute::new(types, terms, self.graph, site, |parameter| {
            generics
                .argument(id.owner, own, parameter)
                .or_else(|| {
                    parent.and_then(|parent| generics.argument(parent, inherited, parameter))
                })
                .or_else(|| {
                    self_type
                        .filter(|&(def, _)| def == parameter)
                        .map(|(_, arg)| arg)
                })
        })
        .with_storage_region_arguments(&scratch.regions, erase_pending)
        .apply_reusing(template, &mut scratch.substitute)?;
        Ok(selected.resolved_type()?)
    }
}

impl Checker<'_> {
    pub(in crate::names::types) fn check_named_opaque_definitions(&mut self) -> Result<()> {
        if !self.graph.requests_feature("type_alias_impl_trait") {
            return Ok(());
        }
        let Some(returns) = &self.typed.opaque_returns else {
            return Ok(());
        };
        let mut work = Vec::new();
        for declaration in &returns.declarations {
            let Shape::Opaque(id, ..) = self.typed.types.get(declaration.application) else {
                continue;
            };
            let def = self.graph.def(id.owner);
            if def.kind == Kind::Alias && def.site.is_some() {
                let hidden = declaration.hidden.ok_or_else(|| {
                    self.error(declaration.source, "opaque alias has no defining use")
                })?;
                work.push((
                    id.owner,
                    declaration.source,
                    declaration.application,
                    hidden,
                ));
            }
        }
        let mut assumptions = super::traits::Assumptions::default();
        let mut solver = super::traits::TraitProof::default();
        let mut proof = regions::Proof::default();
        let mut terms = Terms::default();
        let mut previous_owner = None;
        let mut owner_bounds = Vec::new();
        for (owner, source, application, hidden) in work {
            terms.reset();
            if previous_owner != Some(owner) {
                previous_owner = Some(owner);
                assumptions.clear();
                owner_bounds.clear();
                if let Some(bounds) = self
                    .typed
                    .associated
                    .alias_predicates
                    .as_ref()
                    .and_then(|aliases| aliases.get(&owner))
                {
                    owner_bounds.extend_from_slice(bounds);
                }
                assumptions.extend_predicates(self, source, &owner_bounds)?;
            }
            let binders = self
                .typed
                .contracts
                .arities
                .get(&owner)
                .copied()
                .unwrap_or(0);
            proof.start(binders, 0, &[]);
            for &(site, premise) in owner_bounds.iter().chain(&assumptions.implied) {
                proof.predicate(&self.typed, premise, true, site);
            }
            proof.well_formed(&self.typed, hidden, false, source);
            for (site, predicate) in self.opaque_predicates(source, application, hidden)? {
                if matches!(
                    predicate,
                    Predicate::Trait(_) | Predicate::ProjectionEq(..) | Predicate::ForAll(_)
                ) {
                    if !solver.prove_type_requirement(
                        self,
                        site,
                        &mut terms,
                        &assumptions,
                        predicate,
                        &mut proof,
                    )? {
                        return Err(
                            self.error(site, "opaque hidden type must satisfy the alias bounds")
                        );
                    }
                } else {
                    proof.predicate(&self.typed, predicate, false, site);
                }
            }
            proof.prove_capabilities(&self.typed, self.graph, source, [])?;
            proof.check_outlives(
                self.graph,
                source,
                "opaque hidden type does not satisfy the alias lifetime bounds",
            )?;
        }
        Ok(())
    }

    pub(in crate::names::types) fn check_opaque_template_cycles(&self) -> Result<()> {
        let Some(returns) = &self.typed.opaque_returns else {
            return Ok(());
        };
        let types = &self.typed.types;
        let mut states = HashMap::default();
        let mut pending = Vec::new();
        for declaration in &returns.declarations {
            let Some(hidden) = declaration.hidden else {
                continue;
            };
            let Shape::Opaque(id, ..) = types.get(declaration.application) else {
                unreachable!()
            };
            let declaration_site = self.graph.def(id.owner).site;
            if declaration_site.is_none() && !self.requests.metadata_self_check {
                continue;
            }
            pending.push((hidden, false));
            while let Some((ty, done)) = pending.pop() {
                let shape = types.get(ty);
                if matches!(
                    shape,
                    Shape::Primitive(..)
                        | Shape::Parameter(..)
                        | Shape::Never
                        | Shape::Projection(..)
                ) {
                    // A projection may normalize away its inputs. Its selected
                    // storage is checked during concrete reveal and layout.
                    continue;
                }
                if done {
                    states.insert(ty, true);
                    continue;
                }
                match states.get(&ty).copied() {
                    Some(true) => continue,
                    Some(false) => {
                        return Err(self.error(
                            declaration_site.unwrap_or(declaration.source),
                            "recursive type has infinite size",
                        ));
                    }
                    None => {}
                }
                states.insert(ty, false);
                pending.push((ty, true));
                let arguments = match shape {
                    Shape::Opaque(id, _, _, args) => {
                        pending.extend(returns.get(id).hidden.map(|ty| (ty, false)));
                        args
                    }
                    Shape::Item(_, _, args, _)
                    | Shape::Aggregate(_, _, _, args)
                    | Shape::Future(_, _, args)
                    | Shape::Coroutine(_, args) => args,
                    Shape::Generator(_, item, args) => {
                        pending.push((item, false));
                        args
                    }
                    Shape::Reference(_, _, child)
                    | Shape::Pointer(_, child)
                    | Shape::Array(child, _)
                    | Shape::DependentArray(child, _)
                    | Shape::Slice(child) => {
                        pending.push((child, false));
                        continue;
                    }
                    Shape::Function {
                        parameters, result, ..
                    } => {
                        pending.push((result, false));
                        pending.extend(types.lists.get(parameters).iter().map(|&ty| (ty, false)));
                        continue;
                    }
                    Shape::Tuple(fields) => {
                        pending.extend(types.lists.get(fields).iter().map(|&ty| (ty, false)));
                        continue;
                    }
                    Shape::Closure(_, _, _, environment) => {
                        pending.push((environment, false));
                        continue;
                    }
                    Shape::Object(_, bounds) => {
                        for &bound in types.object_bound_list(bounds) {
                            pending.extend(bound.result().map(|ty| (ty, false)));
                            if let Some(inputs) = bound.inputs() {
                                for ty in types.arguments.resolved_types(inputs.arguments) {
                                    pending.push((ty?, false));
                                }
                            }
                        }
                        continue;
                    }
                    _ => unreachable!(),
                };
                for ty in types.arguments.resolved_types(arguments) {
                    pending.push((ty?, false));
                }
            }
        }
        Ok(())
    }
}

impl Graph {
    pub(in crate::names) fn collect_anonymous_type_inputs(
        &mut self,
        scopes: &HashMap<(ModuleId, crate::syntax::NodeId), ScopeId>,
    ) {
        if !self.syntax_features.impl_traits {
            return;
        }
        let mut inputs = Vec::new();
        let mut work = Vec::new();
        for (index, definition) in self.definitions.iter().enumerate() {
            let Some(source) = definition
                .site
                .filter(|_| definition.kind == Kind::Function)
            else {
                continue;
            };
            let Syntax::Item(item, _) = self.syntax(source) else {
                continue;
            };
            let arena = &self.modules.file(source.file).arena;
            let ItemKind::Function { parameters, .. } = arena.items.records[item.0 as usize].kind
            else {
                continue;
            };
            for parameter in arena.children(parameters) {
                let Some(parameter) = self.unwrapped(source.child(parameter)) else {
                    continue;
                };
                let Syntax::Parameter(_, Some(ty)) = self.syntax(parameter) else {
                    continue;
                };
                work.push(parameter.child(ty));
                while let Some(ty) = self.next_opaque_type(&mut work) {
                    let scope = scopes[&(self.scope(definition.scope).module, source.node)];
                    inputs.push((DefId::new(index), scope, ty));
                    self.collect_anonymous_associated_types(ty, &mut work);
                }
            }
        }
        if !inputs.is_empty() {
            self.anonymous_inputs = AnonymousTypeInputs::Unreserved(inputs.into_boxed_slice());
        }
    }

    fn collect_anonymous_associated_types(&self, ty: Site, work: &mut Vec<Site>) {
        let Syntax::TraitType(true, bounds) = self.syntax(ty) else {
            return;
        };
        let arena = &self.modules.file(ty.file).arena;
        for bound in arena.children(bounds).rev() {
            let Syntax::Bound(false, _, path, _) = self.syntax(ty.child(bound)) else {
                continue;
            };
            let Syntax::Path(_, segments) = self.syntax(ty.child(path)) else {
                continue;
            };
            let Some(segment) = arena.children(segments).next_back() else {
                continue;
            };
            let Syntax::Applied(_, arguments, None, false) = self.syntax(ty.child(segment)) else {
                continue;
            };
            // In `impl Source<Item = impl Value>` the equality introduces
            // another anonymous parameter. Walk these right sides in source
            // order, leaving nested positional arguments to the diagnostic.
            for argument in arena.children(arguments).rev() {
                if let Syntax::Constraint(_, Some(value), _) = self.syntax(ty.child(argument)) {
                    work.push(ty.child(value));
                }
            }
        }
    }

    pub(in crate::names::types) fn reserve_anonymous_type_inputs(&mut self) {
        let AnonymousTypeInputs::Unreserved(_) = &self.anonymous_inputs else {
            return;
        };
        let AnonymousTypeInputs::Unreserved(inputs) = std::mem::take(&mut self.anonymous_inputs)
        else {
            unreachable!()
        };
        let name = self.names.intern("impl Trait");
        let inputs = inputs
            .into_iter()
            .map(|(owner, scope, site)| {
                let parameter = self.new_def(Definition {
                    name,
                    scope,
                    access: self.def(owner).access,
                    site: Some(site),
                    members: None,
                    namespace: Namespace::Type,
                    kind: Kind::Generic,
                });
                (owner, parameter)
            })
            .collect();
        self.anonymous_inputs = AnonymousTypeInputs::Reserved(inputs);
    }

    pub(in crate::names::types) fn anonymous_type_inputs(&self) -> &[(DefId, DefId)] {
        match &self.anonymous_inputs {
            AnonymousTypeInputs::Reserved(inputs) => inputs,
            _ => &[],
        }
    }
}

impl Checker<'_> {
    pub(in crate::names::types) fn check_async_drop_signature(
        &self,
        def: DefId,
        signature: TypeId,
    ) -> crate::names::metadata::WireResult<()> {
        use crate::names::source_bindings::Role;
        const ERROR: &str = "incorrect async drop language item signature";
        let types = &self.typed.types;
        let Shape::Function {
            binders: 1,
            parameters,
            result,
            unsafe_: true,
            abi: Abi::Rust,
            variadic: false,
        } = types.get(signature)
        else {
            return Err(ERROR);
        };
        let [formal] = &self.generics.parameters[self.generics.range(def)] else {
            return Err(ERROR);
        };
        let [input] = types.lists.get(parameters) else {
            return Err(ERROR);
        };
        let region = Region::Bound { depth: 0, index: 0 };
        let Some(target) = self.typed.definitions[formal.def.index()] else {
            return Err(ERROR);
        };
        if formal.sized
            || !matches!(formal.kind, GenericKind::Type)
            || types.get(*input) != Shape::Reference(true, region, target)
        {
            return Err(ERROR);
        }
        let Shape::Opaque(id, _, captured, arguments) = types.get(result) else {
            return Err(ERROR);
        };
        if id.owner != def
            || types.region_lists.get(captured) != [region]
            || types.arguments.get(arguments) != [Argument::Type(target.into())]
        {
            return Err(ERROR);
        }
        let opaque = self
            .typed
            .opaque_declaration(id)
            .map_err(|missing| missing.0)?;
        let [
            (_, Predicate::Trait(future)),
            (_, Predicate::ProjectionEq(output, UNIT)),
        ] = *opaque.bounds
        else {
            return Err(ERROR);
        };
        let Shape::Projection(member, subject, List::EMPTY, List::EMPTY) = types.get(output) else {
            return Err(ERROR);
        };
        if opaque.application != result
            || opaque.hidden.is_some()
            || opaque.parent.is_some()
            || future.subject != result
            || subject != result
            || future.lifetimes != List::EMPTY
            || future.arguments != List::EMPTY
            || self.graph.role(Role::Future) != Some(future.definition)
            || self.graph.role(Role::FutureOutput) != Some(member)
        {
            return Err(ERROR);
        }
        Ok(())
    }
}

impl Annotation<'_, '_> {
    pub(super) fn lower_opaque_return(
        &mut self,
        owner: DefId,
        site: Site,
    ) -> Result<Option<TypeId>> {
        if !(self.checker.for_lowir || self.checker.inspect_traits) {
            return Ok(None);
        }
        let Some(site) = self.checker.graph.unwrapped(site) else {
            return Ok(None);
        };
        let Syntax::TraitType(true, bounds) = self.checker.syntax(site) else {
            return Ok(None);
        };
        let capture = self.impl_trait_capture(site, bounds, true)?;
        let (_, required) = self
            .checker
            .parameter_capabilities(self.checker.children(site, bounds), false)?;
        let (id, opaque) =
            self.reserve_opaque_return(owner, site, (capture, Some(bounds)), required)?;
        let first = self.predicates.len();
        let opaque_frame = self.opaque_result_frame.take();
        self.lower_opaque_bound_list(site, bounds, Predicate::Type(opaque, Region::Static), id)?;
        self.opaque_result_frame = opaque_frame;
        let clauses = self.predicates.split_off(first).into_boxed_slice();
        let returns = self
            .checker
            .typed
            .opaque_returns
            .as_mut()
            .ok_or(Missing("opaque return table"))?;
        let region_map = returns.get_mut(id).region_map.take();
        if let Some(map) = &region_map {
            self.check_opaque_bound_captures(site, &clauses, map)?;
        }
        let quantified_family = self.checker.inspect_generics && clauses.iter().any(|&(_, predicate)| {
            let Predicate::ForAll(id) = predicate else { return false };
            matches!(self.checker.typed.quantified(id).predicate, Predicate::ProjectionEq(left, _)
                if self.checker.family(self.checker.projection_goal(left).0).is_some())
        });
        let declaration = self
            .checker
            .typed
            .opaque_returns
            .as_mut()
            .ok_or(Missing("opaque return table"))?
            .get_mut(id);
        declaration.bounds = clauses;
        declaration.quantified_family = quantified_family;
        declaration.region_map = region_map;
        Ok(Some(opaque))
    }

    /// Lowers a return-position `impl Trait` bound list, allowing omitted
    /// trait lifetime arguments to elide to the function's output lifetime
    /// candidate (e.g., `-> impl Iterator<Item = &str> + Captures`).
    fn lower_opaque_bound_list(
        &mut self,
        site: Site,
        bounds: Children,
        subject: Predicate,
        opaque_id: OpaqueId,
    ) -> Result<()> {
        let first = self.predicates.len();
        let elide_output = self
            .frames
            .last()
            .is_some_and(|frame| matches!(frame.mode, super::LifetimeMode::Output));
        let bounds: Vec<_> = self.checker.children(site, bounds).collect();
        for bound in bounds {
            if matches!(self.checker.syntax(bound), Syntax::PreciseCapture(_)) {
                continue;
            }
            let Syntax::Bound(relaxed, binders, name, constant) = self.checker.syntax(bound) else {
                return Err(self.checker.error(bound, "unsupported outlives bound"));
            };
            let start = self.predicates.len();
            if let Some(binders) = binders {
                if !self.advanced_bounds() {
                    let message = if self.checker.listing.semantics || self.checker.for_lowir {
                        "higher-ranked trait bounds require advanced generic relationships"
                    } else {
                        "unsupported outlives bound"
                    };
                    return Err(self.checker.error(bound, message));
                }
                self.lower_quantified_bound(
                    site,
                    (bound, name),
                    binders,
                    subject,
                    (false, false),
                    None,
                )?;
            } else {
                let mut lowered = false;
                if !relaxed
                    && elide_output
                    && let Predicate::Type(ty, _) = subject
                {
                    lowered = self.lower_elided_opaque_trait_bound(
                        bound,
                        bound.child(name),
                        ty,
                        constant,
                    )?;
                }
                if !lowered {
                    self.lower_single_bound(
                        site,
                        (bound, name),
                        relaxed,
                        subject,
                        (false, false),
                        None,
                    )?;
                }
            }
            if matches!(self.predicates.get(start), Some((_, Predicate::ForAll(_)))) {
                self.checker
                    .typed
                    .opaque_returns
                    .as_mut()
                    .ok_or(Missing("opaque return table"))?
                    .record_quantified_group(
                        opaque_id,
                        start - first..self.predicates.len() - first,
                    )?;
            }
        }
        Ok(())
    }

    fn lower_elided_opaque_trait_bound(
        &mut self,
        bound: Site,
        name: Site,
        subject: TypeId,
        constant: crate::syntax::BoundConst,
    ) -> Result<bool> {
        if is_lifetime(self.checker, name) {
            return Ok(false);
        }
        let Some(definition) = self.checker.resolved_type(name) else {
            return Ok(false);
        };
        if self.checker.graph.def(definition).kind == Kind::TraitAlias
            || !self.checker.trait_bound_identity(definition)
            || self.checker.graph.auto_marker(definition).is_some()
            || self.checker.graph.call_trait(definition).is_some()
            || self.advanced_bounds() && self.source_call_bound_output(name, definition).is_some()
        {
            return Ok(false);
        }
        if self
            .checker
            .typed
            .traits
            .schemas
            .get(&definition)
            .is_none_or(|schema| schema.lifetimes == 0)
        {
            return Ok(false);
        }
        let (lifetimes, mut explicit) = generics::split_arguments(self.checker, name)?;
        if !lifetimes.is_empty() {
            return Ok(false);
        }
        let mut constraints = Vec::new();
        explicit.retain(|&argument| {
            if matches!(self.checker.syntax(argument), Syntax::Constraint(..)) {
                constraints.push(argument);
                false
            } else {
                true
            }
        });
        let before = self.bound_lifetime_state();
        let outer = std::mem::replace(
            &mut self.projection_requirement,
            super::ProjectionRequirement::Bound(name),
        );
        let goal = self.trait_goal_with_arguments(
            name,
            subject.into(),
            definition,
            (lifetimes, explicit),
            (&[], super::RegionOrigin::Annotation, true),
        );
        self.projection_requirement = outer;
        let goal = goal?;
        let types = &mut self.checker.typed.types;
        let application = goal
            .resolve(types, self.terms)
            .map_err(|failure| self.checker.error(name, failure.message()))?
            .ok_or_else(|| self.checker.error(name, super::traits::UNSATISFIED))?;
        self.checker.record_const_bound(
            self.projection_owner,
            bound,
            constant,
            application,
            false,
        )?;
        self.record_bound_lifetimes(bound, application, (false, false), before);
        self.predicates.push((bound, Predicate::Trait(application)));
        self.lower_trait_constraints(constraints, application)?;
        Ok(true)
    }

    pub(super) fn lower_async_return(
        &mut self,
        owner: DefId,
        source: Site,
        output: Term,
    ) -> Result<Term> {
        use crate::names::source_bindings::Role;
        let graph = self.checker.graph;
        let future = graph.role(Role::Future).zip(graph.role(Role::FutureOutput));
        let Some((future, member)) = future else {
            return Err(self.checker.error(
                source,
                "async signature requires the source Future and Output bindings",
            ));
        };
        let output = self
            .terms
            .finish(&mut self.checker.typed.types, output)
            .map_err(|failure| self.checker.error(source, failure.message()))?;
        if !self.checker.typed.types.sized(output) {
            return Err(self.checker.error(source, "async output must be sized"));
        }
        let (id, opaque) = self.reserve_opaque_return(owner, source, (None, None), 0)?;
        let typed = &mut self.checker.typed;
        let application = super::traits::Application {
            definition: future,
            subject: opaque,
            lifetimes: List::EMPTY,
            arguments: List::EMPTY,
        };
        let projection =
            typed
                .types
                .intern(Shape::Projection(member, opaque, List::EMPTY, List::EMPTY));
        typed
            .opaque_returns
            .as_mut()
            .ok_or(Missing("opaque return table"))?
            .get_mut(id)
            .bounds = Box::new([
            (source, Predicate::Trait(application)),
            (source, Predicate::ProjectionEq(projection, output)),
        ]);
        Ok(opaque.into())
    }

    fn reserve_opaque_return(
        &mut self,
        owner: DefId,
        site: Site,
        (capture, bounds): (Option<Site>, Option<Children>),
        required: u8,
    ) -> Result<(OpaqueId, TypeId)> {
        let parent = self.projection_parent;
        let schema =
            parent.and_then(|parent| self.checker.typed.traits.schemas.get(&parent).copied());
        // The return owns all of the surrounding function's parameter slots.
        let frame = self.frames.last_mut().ok_or(Missing("active frame"))?;
        let mut unused: Vec<_> = frame
            .names
            .iter_mut()
            .filter(|(_, slot)| slot.index.is_none())
            .collect();
        unused.sort_unstable_by_key(|(def, _)| **def);
        for (_, slot) in unused {
            slot.index = Some(frame.next);
            frame.next += 1;
        }
        // Before 2024 only free functions and inherent methods restrict
        // capture to lifetimes used in the bounds. A trait method and
        // its implementation both capture all in-scope lifetimes by default.
        let implicit = bounds
            .filter(|_| {
                capture.is_none()
                    && schema.is_none()
                    && frame.next != 0
                    && self.checker.graph.def(owner).kind != Kind::Alias
                    && self
                        .checker
                        .graph
                        .edition_at(site.file, self.checker.span(site).start)
                        < crate::edition::Edition::E2024
                    && parent.is_none_or(|parent| {
                        self.checker.graph.def(parent).site.is_some_and(|source| {
                            matches!(
                                self.checker.item(source).kind,
                                ItemKind::Impl {
                                    trait_path: None,
                                    ..
                                }
                            )
                        })
                    })
            })
            .map(|bounds| Self::legacy_opaque_regions(self.checker, frame, site, bounds));
        let (captured, region_map) =
            self.opaque_captures(owner, parent, capture, implicit.as_deref())?;
        let mut arguments = self.checker.rigid_arguments(owner)?;
        if let Some(parent) = parent {
            let inherited = self.checker.rigid_arguments(parent)?;
            if let Some(schema) = schema {
                arguments.extend(inherited);
                arguments.push(self.checker.typed.definition_type(schema.self_def)?.into());
            } else if !inherited.is_empty() {
                let own = std::mem::replace(&mut arguments, inherited);
                arguments.extend(own);
            }
        }
        let types = &mut self.checker.typed.types;
        let regions = types.region_lists.intern(&captured);
        let arguments = types.arguments.intern(&arguments);
        let returns = self
            .checker
            .typed
            .opaque_returns
            .get_or_insert_with(Box::default);
        let id = returns.reserve(
            owner,
            OpaqueReturn {
                application: UNIT,
                ordinal: u32::try_from(returns.declarations.len())?,
                parent,
                source: site,
                bounds: Box::new([]),
                hidden: None,
                outlives: List::EMPTY,
                trait_result: schema.is_some(),
                quantified_family: false,
                previous: None,
                region_map,
            },
        )?;
        let opaque = types.opaque_return(
            id,
            regions,
            arguments,
            (
                required & (generics::COPY | generics::SOURCE_COPY) != 0,
                required & generics::CLONE != 0,
            ),
        );
        let crate_data = &mut self.checker.typed;
        crate_data
            .opaque_returns
            .as_mut()
            .ok_or(Missing("opaque return table"))?
            .get_mut(id)
            .application = opaque;
        if self.checker.for_lowir
            && schema.is_none()
            && self.checker.graph.def(owner).kind == Kind::Function
        {
            crate_data
                .templates
                .entry(owner)
                .or_insert_with(|| instances::Template::new(std::iter::empty()));
        }
        Ok((id, opaque))
    }

    pub(super) fn anonymous_input(&self, site: Site) -> FactResult<Option<TypeId>> {
        let (Some(owner), Some(&def)) = (self.projection_owner, self.checker.bindings.get(&site))
        else {
            return Ok(None);
        };
        self.checker
            .generics
            .is_anonymous(owner, def)
            .then(|| self.checker.typed.definition_type(def))
            .transpose()
    }

    pub(super) fn lower_anonymous_input_bounds(&mut self) -> Result<()> {
        let Some(owner) = self.projection_owner else {
            return Ok(());
        };
        for index in self.checker.generics.anonymous_parameters(owner) {
            let def = self.checker.generics.parameters[index].def;
            let site = self.checker.graph.def(def).source_site()?;
            let Syntax::TraitType(true, bounds) = self.checker.syntax(site) else {
                unreachable!()
            };
            self.impl_trait_capture(site, bounds, false)?;
            let subject = self.checker.typed.definition_type(def)?;
            self.lower_outlives(
                site,
                bounds,
                Predicate::Type(subject, Region::Static),
                (false, false),
                None,
            )?;
        }
        Ok(())
    }
}

impl OpaqueReturn {
    pub(in crate::names::types) fn captured_region(
        &self,
        captured: &[Region],
        index: usize,
    ) -> Region {
        if let Some(map) = &self.region_map {
            map[index].map_or(Region::Erased, |slot| captured[slot.get() as usize - 1])
        } else {
            captured[index]
        }
    }

    pub(in crate::names::types) fn iter_region_arguments<'a>(
        &'a self,
        captured: &'a [Region],
    ) -> impl ExactSizeIterator<Item = Region> + 'a {
        let count = self
            .region_map
            .as_ref()
            .map_or(captured.len(), |map| map.len());
        (0..count).map(|index| self.captured_region(captured, index))
    }

    pub(in crate::names::types) fn region_arguments(&self, captured: &[Region]) -> Vec<Region> {
        self.iter_region_arguments(captured).collect()
    }
}

impl Annotation<'_, '_> {
    fn impl_trait_capture(
        &self,
        site: Site,
        bounds: Children,
        allow_capture: bool,
    ) -> Result<Option<Site>> {
        let mut capture = None;
        let mut has_trait = false;
        for bound in self.checker.children(site, bounds) {
            match self.checker.syntax(bound) {
                Syntax::PreciseCapture(_) => {
                    if !allow_capture {
                        return Err(self
                            .checker
                            .error(bound, "precise captures require return-position impl Trait"));
                    }
                    if capture.replace(bound).is_some() {
                        return Err(self
                            .checker
                            .error(bound, "impl Trait has multiple precise capture bounds"));
                    }
                }
                Syntax::Bound(_, _, name, _) if !is_lifetime(self.checker, bound.child(name)) => {
                    has_trait = true;
                }
                _ => {}
            }
        }
        if !has_trait {
            return Err(self
                .checker
                .error(site, "impl Trait requires at least one trait bound"));
        }
        Ok(capture)
    }

    /// Edition-2021 return `impl Trait` captures the lifetimes that its bounds
    /// mention, whether written or elided. An elided lifetime is the output
    /// elision lifetime, except inside a function pointer or parenthesized
    /// `Fn(..)` arguments, whose own binder owns their elided lifetimes.
    fn legacy_opaque_regions(
        checker: &Checker<'_>,
        frame: &super::Binder,
        site: Site,
        bounds: Children,
    ) -> Vec<bool> {
        let mut used = vec![false; frame.next as usize];
        // Each entry records whether a nested binder owns its elided lifetimes.
        let mut pending: Vec<_> = checker
            .children(site, bounds)
            .map(|site| (site, false))
            .collect();
        while let Some((site, nested)) = pending.pop() {
            let elides = match checker.syntax(site) {
                Syntax::Name if is_lifetime(checker, site) => {
                    let named = checker
                        .references
                        .get(&site)
                        .and_then(|def| frame.names.get(def))
                        .and_then(|slot| slot.index);
                    if let Some(index) = named {
                        used[index as usize] = true;
                    }
                    named.is_none() && checker.name(site) == "_"
                }
                Syntax::Name => elides_path_lifetimes(checker, site),
                Syntax::Path(_, segments) => {
                    for segment in checker.children(site, segments) {
                        push_segment_arguments(checker, segment, nested, &mut pending);
                    }
                    elides_path_lifetimes(checker, site)
                }
                Syntax::Type(flavor, list) => {
                    let children = checker.children(site, list);
                    let elided = matches!(flavor, TypeFlavor::Ref | TypeFlavor::RefMut)
                        && children.len() == 1;
                    pending.extend(children.map(|child| (child, nested)));
                    elided
                }
                Syntax::TraitType(_, list) => {
                    pending.extend(checker.children(site, list).map(|child| (child, nested)));
                    false
                }
                Syntax::Bound(_, binders, path, _) => {
                    pending.push((site.child(path), nested));
                    pending.extend(
                        binders
                            .into_iter()
                            .flat_map(|list| checker.children(site, list))
                            .map(|binder| (binder, nested)),
                    );
                    false
                }
                Syntax::Applied(..) => {
                    push_segment_arguments(checker, site, nested, &mut pending);
                    false
                }
                Syntax::Constraint(member, ty, bounds) => {
                    push_segment_arguments(checker, site.child(member), nested, &mut pending);
                    pending.extend(ty.map(|node| (site.child(node), nested)));
                    pending.extend(checker.children(site, bounds).map(|bound| (bound, nested)));
                    false
                }
                Syntax::Qualified(subject, qualification, member) => {
                    pending.push((site.child(subject), nested));
                    pending.extend(qualification.map(|node| (site.child(node), nested)));
                    push_segment_arguments(checker, site.child(member), nested, &mut pending);
                    false
                }
                Syntax::FunctionType(id) => {
                    let file = checker.graph.modules.file(site.file);
                    let function = &file.arena.items.function_types[id as usize];
                    pending.extend(
                        checker
                            .children(site, function.parameters)
                            .map(|parameter| (parameter, true)),
                    );
                    pending.extend(function.result.map(|node| (site.child(node), true)));
                    false
                }
                Syntax::Parameter(_, Some(ty))
                | Syntax::Group(ty)
                | Syntax::Attributed(_, _, ty)
                | Syntax::Expansion(_, Some(ty)) => {
                    pending.push((site.child(ty), nested));
                    false
                }
                syntax => {
                    // Function-pointer parameters are field definitions.
                    if let Some((_, _, ty)) = syntax.field() {
                        pending.push((site.child(ty), nested));
                    }
                    false
                }
            };
            if elides
                && !nested
                && let Some(Region::Bound { depth: 0, index }) = frame.candidate
            {
                used[index as usize] = true;
            }
        }
        used
    }

    fn opaque_captures(
        &mut self,
        owner: DefId,
        parent: Option<DefId>,
        capture: Option<Site>,
        implicit: Option<&[bool]>,
    ) -> Result<(Vec<Region>, Option<CaptureIndices>)> {
        let slots = self.frames.last().ok_or(Missing("active frame"))?.next;
        let Some(capture) = capture else {
            let captured: Vec<_> = (0..slots)
                .filter(|&index| implicit.as_ref().is_none_or(|used| used[index as usize]))
                .map(|index| Region::Bound { depth: 0, index })
                .collect();
            let map = (captured.len() < slots as usize).then(|| {
                let mut map = vec![None; slots as usize];
                for (capture, region) in (1..=slots).zip(&captured) {
                    let Region::Bound { index, .. } = *region else {
                        unreachable!()
                    };
                    map[index as usize] = NonZeroU32::new(capture);
                }
                map.into_boxed_slice()
            });
            return Ok((captured, map));
        };
        if !self.checker.generics.anonymous_parameters(owner).is_empty() {
            return Err(self.checker.error(
                capture,
                "precise capture cannot name an anonymous input parameter",
            ));
        }
        let Syntax::PreciseCapture(names) = self.checker.syntax(capture) else {
            unreachable!()
        };
        let names: Vec<_> = self.checker.children(capture, names).collect();
        let mut seen_parameters = HashSet::default();
        let schema =
            parent.and_then(|parent| self.checker.typed.traits.schemas.get(&parent).copied());
        let self_def = schema.map(|schema| schema.self_def);
        let mut region_map = vec![None; slots as usize];
        let mut captured = Vec::new();
        for name in names {
            if is_lifetime(self.checker, name) {
                if !seen_parameters.is_empty() {
                    return Err(self.checker.error(
                        name,
                        "captured lifetimes must precede type and const parameters",
                    ));
                }
                if self.checker.name(name) == "static" {
                    return Err(self
                        .checker
                        .error(name, "precise capture requires a lifetime parameter"));
                }
                let region = self.lifetime(name, Some(name))?;
                let Region::Bound { depth: 0, index } = region else {
                    return Err(self
                        .checker
                        .error(name, "precise capture requires a lifetime parameter"));
                };
                if region_map[index as usize]
                    .replace(table_slot(u32::try_from(captured.len())?)?)
                    .is_some()
                {
                    return Err(self
                        .checker
                        .error(name, "precise capture repeats a parameter"));
                }
                captured.push(region);
            } else {
                let Some(def) = self.checker.references.get(&name).copied().filter(|&def| {
                    Some(def) == self_def
                        || self
                            .checker
                            .generics
                            .parameter_owner(def)
                            .is_some_and(|binder| binder == owner || Some(binder) == parent)
                }) else {
                    return Err(self
                        .checker
                        .error(name, "precise capture names a non-parameter"));
                };
                if !seen_parameters.insert(def) {
                    return Err(self
                        .checker
                        .error(name, "precise capture repeats a parameter"));
                }
            }
        }
        let parameters = self.checker.generics.range(owner).len()
            + parent.map_or(0, |parent| self.checker.generics.range(parent).len())
            + usize::from(self_def.is_some());
        if seen_parameters.len() != parameters {
            return Err(self
                .checker
                .error(capture, "precise capture omits a type or const parameter"));
        }
        if let Some(schema) = schema
            && region_map[..schema.lifetimes as usize]
                .iter()
                .any(Option::is_none)
        {
            return Err(self.checker.error(
                capture,
                "precise trait result capture omits a trait lifetime",
            ));
        }
        // Capture identity follows declaration slots, independent of list spelling.
        captured.sort_unstable_by_key(|region| {
            let Region::Bound { index, .. } = region else {
                unreachable!()
            };
            *index
        });
        for (index, slot) in region_map.iter_mut().flatten().enumerate() {
            *slot = table_slot(u32::try_from(index)?)?;
        }
        let map = (captured.len() != slots as usize).then(|| region_map.into_boxed_slice());
        Ok((captured, map))
    }

    fn check_opaque_bound_captures(
        &mut self,
        site: Site,
        clauses: &[(Site, Predicate)],
        map: &[Option<NonZeroU32>],
    ) -> Result<()> {
        use std::cell::Cell;
        let excluded = Cell::new(false);
        let check = |region, depth| {
            if excludes_region(map, region, depth) {
                excluded.set(true);
            }
            region
        };
        let types = &mut self.checker.typed.types;
        let quantifiers = self.checker.typed.contracts.quantifiers.get();
        self.substitutions.reset();
        for &(_, clause) in clauses {
            match clause {
                Predicate::ForAll(id) => {
                    let predicate =
                        quantifiers.ok_or(Missing("quantifiers"))?.clauses[id.0 as usize].predicate;
                    regions::quantified::rewrite(
                        types,
                        &mut self.substitutions,
                        predicate,
                        &|region, depth| check(region, depth + 1),
                    );
                }
                Predicate::Type(_, region) => {
                    check(region, 0);
                }
                Predicate::Trait(goal) => {
                    for &region in types.region_lists.get(goal.lifetimes) {
                        check(region, 0);
                    }
                    for index in 0..types.arguments.get(goal.arguments).len() {
                        if let Argument::Type(ty) = types.arguments.get(goal.arguments)[index] {
                            self.substitutions
                                .rewrite(types, ty.resolved_type()?, 0, &check);
                        }
                    }
                }
                Predicate::ProjectionEq(left, right) => {
                    self.substitutions.rewrite(types, left, 0, &check);
                    self.substitutions.rewrite(types, right, 0, &check);
                }
                _ => {}
            }
        }
        self.substitutions.reset();
        if excluded.get() {
            return Err(self
                .checker
                .error(site, "opaque bound uses an excluded lifetime capture"));
        }
        Ok(())
    }
}

/// Queues the generic arguments of a path segment. Parenthesized `Fn(..)`
/// arguments and results belong to the bound's own elision binder.
fn push_segment_arguments(
    checker: &Checker<'_>,
    site: Site,
    nested: bool,
    pending: &mut Vec<(Site, bool)>,
) {
    if let Syntax::Applied(_, arguments, result, parenthesized) = checker.syntax(site) {
        let nested = nested || parenthesized;
        pending.extend(
            checker
                .children(site, arguments)
                .map(|argument| (argument, nested)),
        );
        pending.extend(result.map(|node| (site.child(node), nested)));
    }
}

/// Whether a nominal type path leaves its declared lifetime arguments to
/// elision, as `Wrapper` does for `struct Wrapper<'a>`.
fn elides_path_lifetimes(checker: &Checker<'_>, site: Site) -> bool {
    let Some(&def) = checker.references.get(&site) else {
        return false;
    };
    let has_lifetimes = match checker.graph.def(def).kind {
        Kind::Struct | Kind::Enum | Kind::Alias => {
            checker
                .typed
                .contracts
                .arities
                .get(&def)
                .is_some_and(|&arity| arity != 0)
                && checker.family(def).is_none()
        }
        Kind::Trait => checker
            .typed
            .traits
            .schemas
            .get(&def)
            .is_some_and(|schema| schema.lifetimes != 0),
        _ => false,
    };
    if !has_lifetimes {
        return false;
    }
    // Nominal `Self` resolves to its declaration but names the applied type.
    let mut head = site;
    if let Syntax::Path(_, segments) = checker.syntax(head)
        && let Some(last) = checker.children(head, segments).next_back()
    {
        head = last;
    }
    if let Syntax::Applied(base, ..) = checker.syntax(head) {
        head = head.child(base);
    }
    if matches!(checker.syntax(head), Syntax::Name) && checker.name(head) == "Self" {
        return false;
    }
    match path_argument_sites(checker, site, false) {
        Ok(Some(mut arguments)) => !arguments.any(|argument| is_lifetime(checker, argument)),
        Ok(None) => true,
        // Lowering reports malformed arguments.
        Err(_) => false,
    }
}

pub(in crate::names::types) fn excludes_region(
    map: &[Option<NonZeroU32>],
    region: Region,
    nesting: u32,
) -> bool {
    matches!(region, Region::Bound { depth, index } if depth == nesting
        && map.get(index as usize).is_none_or(Option::is_none))
}
