mod generics;

use super::super::declarations::receivers::OwnerKind;
use super::super::regions::{Capability, Predicate};
use super::{
    Argument, BufWriter, Checker, ConstArgument, DefId, Graph, HashMap, List, Namespace, Region,
    RegionFact, RegionOrigin, SemanticView, Shape, Site, Syntax, TypedCrate, Write, io, site_key,
    write_spelling,
};
use crate::fasthash::HashSet;
use crate::names::types::FactResult;
use crate::syntax::items::GenericKind;

impl Checker<'_> {
    pub(in crate::names::types) fn retain_semantic_parameters(&mut self) -> FactResult<()> {
        use crate::names::Kind;
        self.retain_trait_alias_parameters();
        let mut lifetime_count = HashMap::default();
        let mut lifetime_parameters = Vec::new();
        let owners = self
            .generics
            .parameters
            .iter()
            .map(|parameter| parameter.owner)
            .chain(self.typed.traits.identities.keys().copied())
            .chain(
                self.typed
                    .traits
                    .results
                    .as_ref()
                    .and_then(|results| results.families.as_ref())
                    .into_iter()
                    .flat_map(|families| families.members.keys().copied()),
            );
        for owner in owners {
            if lifetime_count.contains_key(&owner) {
                continue;
            }
            let definition = self.graph.def(owner);
            let Some(source) = definition.site else {
                lifetime_count.insert(owner, 0);
                continue;
            };
            let mut count = 0u32;
            let captures = self.family(owner).map_or(0, |family| family.captures);
            for site in self
                .children(source, self.item(source).generics)
                .filter_map(|site| self.graph.unwrapped(site))
            {
                let Syntax::Generic(index) = self.syntax(site) else {
                    unreachable!()
                };
                if !matches!(
                    self.graph.modules.file(site.file).arena.items.generics[index as usize].kind,
                    GenericKind::Lifetime
                ) {
                    break;
                }
                if definition.kind != Kind::Function {
                    lifetime_parameters.push((
                        owner,
                        self.bindings[&site],
                        Region::Bound {
                            depth: 0,
                            index: captures + count,
                        },
                    ));
                }
                count += 1;
            }
            lifetime_count.insert(
                owner,
                if definition.kind == Kind::Function {
                    0
                } else {
                    count
                },
            );
        }
        lifetime_parameters.sort_unstable_by_key(|&(owner, def, _)| (owner, def));
        self.typed.associated.lifetime_parameters = lifetime_parameters;
        // Source headers can be inspected without instantiating a body.
        // Materialize their declared slots before formatting the inventory.
        for slot in 0..self.generics.parameters.len() {
            let parameter = self.generics.parameters[slot];
            self.reserve_rigid_parameter(slot)?;
            let ordinal =
                crate::source::output_index(slot - self.generics.range(parameter.owner).start)?;
            let origin = self
                .typed
                .types
                .parameter_origins
                .entry(parameter.def)
                .or_insert((parameter.owner, ordinal));
            origin.1 += lifetime_count
                .get(&parameter.owner)
                .copied()
                .unwrap_or_default();
        }
        let inventory = &mut self.typed.associated;
        for param in &self.generics.parameters {
            let argument = match param.kind {
                GenericKind::Type => self.typed.definitions[param.def.index()]
                    .ok_or(crate::source::Missing("semantic type parameter"))?
                    .into(),
                GenericKind::Const => Argument::Const(ConstArgument::Parameter(param.def)),
                GenericKind::Lifetime => unreachable!(),
            };
            inventory.parameters.push((
                param.owner,
                param.def,
                argument,
                self.generics.defaults.get(&param.def).copied(),
            ));
        }
        for owner in inventory
            .owners
            .iter()
            .filter(|owner| matches!(owner.kind, OwnerKind::Trait(_)))
        {
            let def = owner.self_def;
            let ty = self.typed.definitions[def.index()]
                .ok_or(crate::source::Missing("semantic trait self type"))?;
            inventory.parameters.push((def, def, ty.into(), None));
        }
        if let Some(headers) = &self.graph.call_traits {
            for (&owner, &(subject, arguments)) in
                headers.definitions.iter().zip(&headers.parameters)
            {
                if let (Some(subject_ty), Some(arguments_ty)) = (
                    self.typed.definitions[subject.index()],
                    self.typed.definitions[arguments.index()],
                ) {
                    inventory
                        .parameters
                        .push((subject, subject, subject_ty.into(), None));
                    inventory
                        .parameters
                        .push((owner, arguments, arguments_ty.into(), None));
                }
            }
        }
        inventory
            .parameters
            .sort_unstable_by_key(|&(owner, def, ..)| (owner, def));
        Ok(())
    }
}

pub(super) struct DefinitionOrder {
    prefix: usize,
    first_parameter: usize,
    after_parameters: usize,
    parameters: Vec<DefId>,
    indices: Vec<usize>,
}

impl DefinitionOrder {
    pub(super) fn new(graph: &Graph, parameters: &[DefId], view: SemanticView) -> Self {
        let prefix = graph
            .primitive_base
            .map_or(0, |base| base.index() + super::super::METADATA_PRIMITIVES);
        let end = prefix
            + graph
                .definitions
                .iter()
                .skip(prefix)
                .take_while(|def| {
                    def.kind == crate::names::Kind::Generic && def.namespace == Namespace::Lifetime
                })
                .count();
        let anonymous = if view == SemanticView::Generic {
            graph.anonymous_type_inputs()
        } else {
            &[]
        };
        let values = &parameters[..parameters.partition_point(|id| id.index() < prefix)];
        let mut next_value = values.iter().copied().peekable();
        let first_parameter = prefix - values.len();
        let mut compacted = 0;
        let mut moved = anonymous.iter().map(|&(_, def)| def).peekable();
        let mut shift = anonymous.len();
        let mut indices = Vec::with_capacity(graph.definitions.len());
        for index in 0..graph.definitions.len() {
            let def = DefId::new(index);
            if index < prefix && next_value.next_if_eq(&def).is_none() {
                indices.push(compacted);
                compacted += 1;
            } else {
                if moved.next_if_eq(&def).is_some() {
                    shift -= 1;
                }
                indices.push(index + shift);
            }
        }
        let mut parameters = Vec::with_capacity(values.len() + end - prefix + anonymous.len());
        parameters.extend(values.iter().copied());
        parameters.extend((prefix..end).map(DefId::new));
        parameters.extend(anonymous.iter().map(|&(_, def)| def));
        parameters.sort_by_cached_key(|&def| {
            let definition = graph.def(def);
            let site = definition.site.unwrap();
            let span = graph.modules.file(site.file).span(site.node);
            let mut owner = definition.scope;
            while !graph
                .scope(owner)
                .flags
                .has(crate::names::ScopeFlags::BARRIER)
            {
                owner = graph.scope(owner).parent.unwrap();
            }
            let written = !matches!(graph.syntax(site), Syntax::TraitType(true, _));
            (owner, written, span.start, site_key(site))
        });
        for (index, def) in parameters.iter().enumerate() {
            indices[def.index()] = first_parameter + index;
        }
        Self {
            prefix,
            first_parameter,
            after_parameters: end,
            parameters,
            indices,
        }
    }

    pub(super) fn number(&self, def: DefId) -> usize {
        self.indices[def.index()]
    }

    pub(super) fn definitions(&self, len: usize) -> impl Iterator<Item = DefId> + '_ {
        (0..self.prefix)
            .filter(|&index| self.indices[index] < self.first_parameter)
            .map(DefId::new)
            .chain(self.parameters.iter().copied())
            .chain(
                (self.after_parameters..len).map(DefId::new).filter(|&def| {
                    self.number(def) >= self.first_parameter + self.parameters.len()
                }),
            )
    }
}

impl TypedCrate {
    pub(crate) fn write_semantics(
        &self,
        graph: &Graph,
        output: impl Write,
        view: SemanticView,
        counts: Option<&mut dyn Write>,
    ) -> io::Result<()> {
        let traits = view != SemanticView::Crate;
        let mut out = BufWriter::new(output);
        let header = match view {
            SemanticView::Crate => "semantic-crate 1",
            SemanticView::Trait => "trait-semantics 1",
            SemanticView::Generic => "generic-semantics 1",
        };
        writeln!(out, "{header}")?;
        let order = DefinitionOrder::new(graph, &self.generic_parameters, view);
        let call_headers = graph
            .call_traits
            .as_deref()
            .map(|headers| headers.definitions[0].index()..=headers.output.index());
        self.types.write_type_table(
            &mut out,
            &self.generic_parameters,
            Some(view),
            None,
            |def| {
                if call_headers
                    .as_ref()
                    .is_some_and(|headers| headers.contains(&def.index()))
                {
                    order.number(def)
                } else {
                    super::super::store::declaration_number(def, &self.generic_parameters)
                }
            },
        )?;
        for def in order.definitions(self.definitions.len()) {
            let declaration = graph.def(def);
            if let Some(ty) = self.definitions[def.index()]
                && (declaration.kind != crate::names::Kind::Variant
                    || declaration.namespace == Namespace::Value)
            {
                Self::write_definition(
                    graph,
                    &mut out,
                    def,
                    ty,
                    order.number(def),
                    view == SemanticView::Generic,
                )?;
            }
        }
        self.write_associated(graph, &mut out, &order)?;
        self.write_semantic_parameters(&mut out, &order)?;
        let predicates = self.write_semantic_predicates(graph, &mut out, &order, traits)?;
        self.write_trait_implementations(graph, &mut out, &order, traits)?;
        let mut calls: Vec<_> = self.associated.calls.iter().collect();
        calls.sort_unstable_by_key(|&(&site, _)| site_key(site));
        for (&site, call) in calls {
            let Shape::Item(method, ..) = self.types.get(call.callable) else {
                unreachable!()
            };
            let (method, origin) = match self.traits.dot_methods.get(&site) {
                Some(&(method, bound)) => (method, if bound { "bound" } else { "lexical" }),
                None => (method, "inherent"),
            };
            let method = order.number(method);
            write!(
                out,
                "method-call source={site} method={method} callable={} dereferences={} borrow=",
                call.callable, call.dereferences
            )?;
            if let Some(borrow) = call.borrow {
                write!(out, "{borrow}")?;
            } else {
                write!(out, "-")?;
            }
            writeln!(out, " receiver={} origin={origin}", call.receiver)?;
        }
        let mut paths: Vec<_> = self.associated.paths.iter().collect();
        paths.sort_unstable_by_key(|&&(site, ..)| site_key(site));
        for &(site, method, owner, prefix, annotation) in paths {
            let method = order.number(method);
            let owner = order.number(owner);
            writeln!(
                out,
                "inherent-path source={site} method={method} implementation={owner} prefix={prefix} annotation={annotation}"
            )?;
        }
        let mut trait_paths: Vec<_> = self.traits.paths.iter().collect();
        trait_paths.sort_unstable_by_key(|&&(site, ..)| site_key(site));
        let concrete_dependencies = self
            .traits
            .constants
            .as_ref()
            .and_then(|constants| constants.concrete_dependencies.as_deref());
        for &(site, method, trait_def, subject, explicit, bound) in trait_paths {
            let qualifier = if explicit { "explicit" } else { "implicit" };
            // A generic initializer uses its bound until evaluation proves
            // a separate concrete application at this dependency.
            let origin =
                if bound && !concrete_dependencies.is_some_and(|sites| sites.contains(&site)) {
                    "bound"
                } else {
                    "ordinary"
                };
            write!(
                out,
                "trait-path source={site} method={} trait={} qualifier={qualifier} origin={origin} subject-source=",
                order.number(method),
                order.number(trait_def)
            )?;
            if let Some(subject) = subject {
                writeln!(out, "{subject}")?;
            } else {
                writeln!(out, "-")?;
            }
        }
        // The callable's written requirements precede its dispatch. A result
        // that reaches past those requirements retains its inherited proof after it.
        let (projection_uses, inherited_projection_uses) =
            self.traits
                .results
                .as_ref()
                .map_or((&[][..], &[][..]), |results| {
                    (
                        results.projection_uses.as_slice(),
                        results.inherited_projection_uses.as_slice(),
                    )
                });
        let constant_type_uses = self.traits.constants.as_ref().map_or(&[][..], |constants| {
            constants.type_formation_uses.as_slice()
        });
        let mut additional: HashSet<_> = constant_type_uses
            .iter()
            .chain(projection_uses)
            .chain(inherited_projection_uses)
            .copied()
            .collect();
        if !additional.is_empty() {
            // Body formation and written callable requirements can already
            // supply this proof at the same site. Preserve its first owner.
            for usage in self.traits.uses.iter().chain(&self.traits.dispatch_uses) {
                additional.remove(usage);
            }
        }
        let mut uses: Vec<_> = self
            .traits
            .uses
            .iter()
            .chain(
                constant_type_uses
                    .iter()
                    .chain(projection_uses)
                    .filter(|&usage| additional.remove(usage)),
            )
            .chain(&self.traits.dispatch_uses)
            .collect();
        uses.extend(
            inherited_projection_uses
                .iter()
                .filter(|&usage| additional.remove(usage)),
        );
        uses.sort_by_key(|&&(site, ..)| site_key(site));
        let use_count = uses.len();
        for &(site, owner, lifetimes, args) in uses {
            write!(
                out,
                "implementation-use source={site} owner={} arguments=[",
                order.number(owner)
            )?;
            self.write_trait_arguments(&mut out, lifetimes, args)?;
            writeln!(out)?;
        }
        self.write_semantic_regions(&mut out, traits)?;
        let type_counts = if traits {
            self.write_associated_types(&mut out, &order, graph)?
        } else {
            [0; 4]
        };
        let constant_counts = if traits {
            self.write_constant_selections(&mut out, &order)?
        } else {
            [0; 3]
        };
        let (normalized_nodes, normalized_definitions) = if traits {
            (
                self.write_normalized_nodes(&mut out)?,
                self.write_normalized_definitions(&mut out, &order)?,
            )
        } else {
            (0, 0)
        };
        let generic_counts = (view == SemanticView::Generic)
            .then(|| self.write_advanced_generics(&mut out, &order))
            .transpose()?;
        // Presentation assigns dense numbers to reachable rows. Keep the
        // same traversal for counts, discarding rows before this footer.
        let mut out: &mut dyn Write = if let Some(summary) = counts {
            summary
        } else {
            out.write_all(b"eof ")?;
            &mut out
        };
        write!(
            out,
            "owners={} members={} parameters={} predicates={predicates} impls={} calls={} paths={} impl-uses={}",
            self.associated.owners.len(),
            self.associated.members.len(),
            self.associated.parameters.len() + self.associated.lifetime_parameters.len(),
            self.traits.implementations.len(),
            self.associated.calls.len(),
            self.associated.paths.len() + self.traits.paths.len(),
            use_count,
        )?;
        if traits {
            let [members, contracts, bounds, constants] = type_counts;
            let [implementations, uses, dispatches] = constant_counts;
            write!(
                out,
                " type-members={members} constant-members={constants} result-contracts={contracts} result-bounds={bounds} impl-constants={implementations} constant-uses={uses} constant-dispatches={dispatches} normalized-nodes={normalized_nodes} normalized-definitions={normalized_definitions}"
            )?;
        }
        if let Some(counts) = generic_counts {
            counts.write(&mut out)?;
        }
        writeln!(out)?;
        out.flush()
    }

    fn write_normalized_definitions(
        &self,
        out: &mut impl Write,
        order: &DefinitionOrder,
    ) -> io::Result<usize> {
        let Some(definitions) = &self.normalized_definitions else {
            return Ok(0);
        };
        let mut definitions: Vec<_> = definitions.iter().collect();
        definitions.sort_unstable_by_key(|&(&def, _)| order.number(def));
        for &(&def, &(original, result)) in &definitions {
            writeln!(
                out,
                "normalized-definition def={} original={original} result={result}",
                order.number(def)
            )?;
        }
        Ok(definitions.len())
    }

    fn write_normalized_nodes(&self, out: &mut impl Write) -> io::Result<usize> {
        let Some(nodes) = &self.normalized_nodes else {
            return Ok(0);
        };
        let mut nodes: Vec<_> = nodes.iter().collect();
        nodes.sort_unstable_by_key(|&(&site, _)| site_key(site));
        for &(&site, &(original, result)) in &nodes {
            writeln!(
                out,
                "normalized-node source={site} original={original} result={result}"
            )?;
        }
        Ok(nodes.len())
    }

    fn write_associated_types(
        &self,
        out: &mut impl Write,
        order: &DefinitionOrder,
        graph: &Graph,
    ) -> io::Result<[usize; 4]> {
        let mut counts = [0; 4];
        for member in &self.associated.members {
            if self.traits.constant_owner(member.def).is_some() {
                let def = order.number(member.def);
                let ty = self.definition_type(member.def)?;
                writeln!(out, "associated-constant def={def} type={ty}")?;
                counts[3] += 1;
                continue;
            }
            if graph.def(member.def).kind != crate::names::Kind::Alias {
                continue;
            }
            let ty = self.definition_type(member.def)?;
            let def = order.number(member.def);
            writeln!(out, "associated-type def={def} type={ty}")?;
            counts[0] += 1;
            if !matches!(self.types.get(ty), Shape::Projection(def, ..) if def == member.def
                && self.types.is_formal_projection(def, ty))
            {
                continue;
            }
            let contract = self
                .traits
                .results()?
                .retained_contract(&self.types, member.def, ty);
            writeln!(out, "result-contract def={def} projection={ty}")?;
            counts[1] += 1;
            for (index, predicate) in contract.enumerate() {
                write!(out, "result-bound def={def} index={index} ")?;
                match predicate {
                    Predicate::Type(ty, region) => {
                        writeln!(out, "subject={ty} bound=outlives:{region}")?;
                    }
                    Predicate::Capability(ty, capability, _) => {
                        writeln!(out, "subject={ty} bound={}", capability_name(capability))?;
                    }
                    Predicate::Trait(goal) => self.write_trait_application(out, order, goal)?,
                    Predicate::ProjectionEq(left, right) => {
                        writeln!(out, "subject={left} bound=projection-equal:{right}")?;
                    }
                    Predicate::ForAll(id) => writeln!(out, "forall={}", id.0)?,
                    _ => unreachable!(),
                }
                counts[2] += 1;
            }
        }
        Ok(counts)
    }

    fn write_constant_selections(
        &self,
        out: &mut impl Write,
        order: &DefinitionOrder,
    ) -> io::Result<[usize; 3]> {
        let Some(constants) = &self.traits.constants else {
            return Ok([0; 3]);
        };
        let mut implementations = 0;
        for implementation in &self.traits.implementations {
            for choice in constants.implementations(implementation.owner) {
                writeln!(
                    out,
                    "impl-constant owner={} declaration={} selected={} default={}",
                    order.number(implementation.owner),
                    order.number(choice.declaration),
                    order.number(choice.selected),
                    choice.declaration == choice.selected,
                )?;
                implementations += 1;
            }
        }
        let mut uses: Vec<_> = constants.uses().collect();
        uses.sort_unstable_by_key(|&(site, _)| site_key(site));
        for &(site, use_) in &uses {
            write!(
                out,
                "constant-use source={site} definition={} arguments=[",
                order.number(use_.declaration)
            )?;
            self.write_trait_arguments(out, use_.lifetimes, use_.arguments)?;
            writeln!(out)?;
        }
        let mut dispatches: Vec<_> = constants.dispatches.iter().copied().collect();
        dispatches.sort_unstable_by_key(|&(declared, selected)| {
            (
                order.number(declared.declaration),
                declared.lifetimes,
                declared.arguments,
                order.number(selected.declaration),
                selected.lifetimes,
                selected.arguments,
            )
        });
        for (declared, selected) in &dispatches {
            write!(
                out,
                "constant-dispatch declaration={} arguments=[",
                order.number(declared.declaration)
            )?;
            self.write_trait_arguments(out, declared.lifetimes, declared.arguments)?;
            write!(
                out,
                " selected={} arguments=[",
                order.number(selected.declaration)
            )?;
            self.write_trait_arguments(out, selected.lifetimes, selected.arguments)?;
            writeln!(out)?;
        }
        Ok([implementations, uses.len(), dispatches.len()])
    }

    fn write_semantic_parameters<W: Write>(
        &self,
        out: &mut W,
        order: &DefinitionOrder,
    ) -> io::Result<()> {
        let region = |out: &mut W, (owner, def, region)| {
            let (owner, def) = (order.number(owner), order.number(def));
            writeln!(
                out,
                "parameter owner={owner} binding={def} argument=region:{region} default=-"
            )
        };
        let mut lifetimes = self
            .associated
            .lifetime_parameters
            .iter()
            .copied()
            .peekable();
        for &(owner, def, argument, default) in &self.associated.parameters {
            while let Some(parameter) = lifetimes.next_if(|&(binder, ..)| binder <= owner) {
                region(out, parameter)?;
            }
            let (owner, def) = (order.number(owner), order.number(def));
            write!(out, "parameter owner={owner} binding={def} argument=")?;
            let parameters = Some(self.generic_parameters.as_slice());
            self.types.write_type_argument(out, argument, parameters)?;
            write!(out, " default=")?;
            if let Some(default) = default {
                self.types.write_type_argument(out, default, parameters)?;
            } else {
                write!(out, "-")?;
            }
            writeln!(out)?;
        }
        for parameter in lifetimes {
            region(out, parameter)?;
        }
        Ok(())
    }

    fn write_associated(
        &self,
        graph: &Graph,
        out: &mut impl Write,
        order: &DefinitionOrder,
    ) -> io::Result<()> {
        for (index, owner) in self.associated.owners.iter().enumerate() {
            let def = owner.self_def;
            let source = graph.def(def).source_site()?;
            let ty = self.definition_type(def)?;
            let unsafe_ = owner.unsafe_;
            let def = order.number(def);
            match owner.kind {
                OwnerKind::Trait(trait_def) => {
                    let auto = if self.traits.is_auto(trait_def) {
                        " auto=true"
                    } else {
                        ""
                    };
                    write!(
                        out,
                        "associated-owner {index} kind=trait self-def={def} self={ty} source={source}{auto} trait={} unsafe={unsafe_} name=\"",
                        order.number(trait_def)
                    )?;
                    write_spelling(out, graph.names.get(graph.def(trait_def).name).as_bytes())?;
                    writeln!(out, "\"")?;
                }
                OwnerKind::TraitImpl(_) => writeln!(
                    out,
                    "associated-owner {index} kind=trait-impl self-def={def} self={ty} source={source} unsafe={unsafe_}"
                )?,
                OwnerKind::Inherent => writeln!(
                    out,
                    "associated-owner {index} kind=inherent self-def={def} self={ty} source={source} unsafe={unsafe_}"
                )?,
            }
        }
        for member in &self.associated.members {
            write!(
                out,
                "associated-member def={} owner={}",
                order.number(member.def),
                member.owner
            )?;
            if let Some((receiver, references)) = member.receiver {
                write!(out, " receiver={receiver} references={references}")?;
            }
            writeln!(out)?;
        }
        Ok(())
    }

    fn write_semantic_predicates(
        &self,
        graph: &Graph,
        out: &mut impl Write,
        order: &DefinitionOrder,
        trait_inspection: bool,
    ) -> io::Result<usize> {
        let mut owners: Vec<_> = self
            .associated
            .predicates
            .keys()
            .chain(
                self.associated
                    .alias_predicates
                    .iter()
                    .flat_map(|aliases| aliases.keys()),
            )
            .chain(self.traits.identities.keys())
            .chain(self.contracts.nominals.keys())
            .chain(self.contracts.signatures.keys())
            .chain(self.associated.members.iter().filter_map(|member| {
                self.traits.results.as_ref().and_then(|results| {
                    results
                        .written_contract(member.def)
                        .iter()
                        .any(|&(_, predicate)| {
                            matches!(
                                predicate,
                                Predicate::Trait(_)
                                    | Predicate::Type(..)
                                    | Predicate::ProjectionEq(..)
                                    | Predicate::ForAll(_)
                            )
                        })
                        .then_some(&member.def)
                })
            }))
            .chain(
                self.traits
                    .results
                    .as_ref()
                    .and_then(|results| results.families.as_ref())
                    .into_iter()
                    .flat_map(|families| families.members.keys()),
            )
            .copied()
            .collect();
        owners.sort_unstable();
        owners.dedup();
        let mut count = 0;
        for owner in owners {
            let identity = self.traits.identities.get(&owner).copied();
            let group_trait_header = trait_inspection && identity.is_some();
            let predicates = self
                .associated
                .predicates
                .get(&owner)
                .or_else(|| self.associated.alias_predicates.as_ref()?.get(&owner))
                .map(Vec::as_slice)
                .or_else(|| {
                    self.contracts
                        .nominals
                        .get(&owner)
                        .map(|nominal| nominal.declared.as_slice())
                })
                .or_else(|| {
                    self.contracts.signatures.get(&owner).map(|signature| {
                        let inherited = self
                            .associated
                            .method_predicate_owner(owner)
                            .and_then(|parent| self.associated.predicates.get(&parent))
                            .map_or(0, Vec::len);
                        &signature.predicates[..signature.predicates.len() - inherited]
                    })
                })
                .unwrap_or_default();
            let predicate_at = |index| {
                let (site, mut predicate) = predicates[index];
                if trait_inspection
                    && let Some(&normalized) = self
                        .traits
                        .normalized_predicates
                        .as_ref()
                        .and_then(|predicates| predicates.get(&(owner, index)))
                {
                    predicate = normalized;
                }
                if let Predicate::Trait(goal) = &mut predicate
                    && let Some(&lifetimes) = self
                        .traits
                        .conformed_lifetimes
                        .as_deref()
                        .and_then(|matched| matched.get(&(owner, index)))
                {
                    goal.lifetimes = lifetimes;
                }
                (site, predicate)
            };
            let is_equality = |&(_, predicate): &(Site, Predicate)| {
                matches!(predicate, Predicate::ProjectionEq(..))
                    || matches!(predicate, Predicate::ForAll(id)
                        if matches!(self.quantified(id).predicate, Predicate::ProjectionEq(..)))
            };
            let parameter_bounds = self
                .traits
                .trait_parameter_bounds
                .as_deref()
                .filter(|_| group_trait_header)
                .and_then(|headers| headers.get(&owner))
                .cloned()
                .unwrap_or_default();
            if group_trait_header {
                if !parameter_bounds.is_empty() {
                    count += self.write_predicates(
                        out,
                        order,
                        owner,
                        parameter_bounds
                            .clone()
                            .map(predicate_at)
                            .filter(|row| !is_equality(row)),
                    )?;
                }
                count += self.write_supertrait_predicates(out, order, owner)?;
            }
            count += self.write_predicates(
                out,
                order,
                owner,
                (0..parameter_bounds.start)
                    .chain(parameter_bounds.end..predicates.len())
                    .map(predicate_at)
                    .filter(|row| !group_trait_header || !is_equality(row)),
            )?;
            if let Some(results) = &self.traits.results {
                if let Some(family) = results
                    .families
                    .as_ref()
                    .and_then(|families| families.members.get(&owner))
                {
                    count +=
                        self.write_predicates(
                            out,
                            order,
                            owner,
                            family.predicates.iter().copied().filter(|&(_, predicate)| {
                                !matches!(predicate, Predicate::Region(..))
                            }),
                        )?;
                }
                count +=
                    self.write_predicates(
                        out,
                        order,
                        owner,
                        results.written_contract(owner).iter().copied().filter(
                            |&(_, predicate)| !matches!(predicate, Predicate::Capability(..)),
                        ),
                    )?;
            }
            if let Some(goal) = identity {
                if !group_trait_header {
                    count += self.write_supertrait_predicates(out, order, owner)?;
                }
                let source = graph.def(owner).source_site()?;
                count +=
                    self.write_predicates(out, order, owner, [(source, Predicate::Trait(goal))])?;
                if group_trait_header {
                    count += self.write_predicates(
                        out,
                        order,
                        owner,
                        (0..predicates.len()).map(predicate_at).filter(is_equality),
                    )?;
                }
            }
            if let Some(predicates) = self.traits.elaborated.get(&owner) {
                count += self.write_predicates(out, order, owner, predicates.iter().copied())?;
            }
        }
        Ok(count)
    }

    fn write_predicates(
        &self,
        out: &mut impl Write,
        order: &DefinitionOrder,
        owner: DefId,
        predicates: impl IntoIterator<Item = (Site, Predicate)>,
    ) -> io::Result<usize> {
        let mut count = 0;
        let number = order.number(owner);
        for (source, predicate) in predicates {
            if matches!(predicate, Predicate::Region(..) | Predicate::WellFormed(_)) {
                continue;
            }
            write!(out, "predicate owner={number} source={source} ")?;
            self.write_generic_clause(out, order, predicate)?;
            count += 1;
        }
        Ok(count)
    }

    fn write_supertrait_predicates(
        &self,
        out: &mut impl Write,
        order: &DefinitionOrder,
        owner: DefId,
    ) -> io::Result<usize> {
        let supers = self
            .traits
            .supertraits
            .get(&owner)
            .into_iter()
            .flatten()
            .map(|&(site, goal)| (site, Predicate::Trait(goal)));
        self.write_predicates(out, order, owner, supers)
    }

    fn write_trait_implementations(
        &self,
        graph: &Graph,
        out: &mut impl Write,
        order: &DefinitionOrder,
        traits: bool,
    ) -> io::Result<()> {
        let mut members = Vec::new();
        for implementation in &self.traits.implementations {
            let owner = order.number(implementation.owner);
            let source = graph.def(implementation.owner).source_site()?;
            write!(out, "impl owner={owner} source={source} ")?;
            self.write_trait_application(out, order, implementation.application)?;
            for method in &self.traits.methods
                [implementation.methods.0 as usize..implementation.methods.1 as usize]
            {
                let declaration = order.number(method.declaration);
                let selected = order.number(method.selected);
                let default = declaration == selected;
                writeln!(
                    out,
                    "impl-method owner={owner} declaration={declaration} selected={selected} default={default}"
                )?;
            }
            if traits && let Some(results) = &self.traits.results {
                members.clear();
                members.extend_from_slice(results.members(implementation.owner));
                members.sort_unstable_by_key(|&(declaration, _)| order.number(declaration));
                for &(declaration, definition) in &members {
                    writeln!(
                        out,
                        "impl-type owner={owner} declaration={} definition={}",
                        order.number(declaration),
                        order.number(definition)
                    )?;
                }
            }
        }
        Ok(())
    }

    fn write_trait_application(
        &self,
        out: &mut impl Write,
        order: &DefinitionOrder,
        goal: super::super::declarations::traits::Application,
    ) -> io::Result<()> {
        write!(
            out,
            "subject={} bound=trait:{} arguments=[",
            goal.subject,
            order.number(goal.definition)
        )?;
        self.write_trait_arguments(out, goal.lifetimes, goal.arguments)?;
        writeln!(out)
    }

    fn write_trait_arguments(
        &self,
        out: &mut impl Write,
        lifetimes: List,
        arguments: List,
    ) -> io::Result<()> {
        self.types
            .write_applied_arguments(out, lifetimes, arguments, &self.generic_parameters)
    }

    fn write_semantic_regions(&self, out: &mut impl Write, traits: bool) -> io::Result<()> {
        let const_arguments = self.contracts.const_arguments.as_deref();
        let scoped = self.contracts.scoped_proofs.iter().flat_map(|scoped| {
            scoped.scopes.iter().map(|scope| {
                (
                    &self.contracts.dispatch_proofs[scope.proof as usize],
                    scoped.layout(scope),
                )
            })
        });
        let proof_ranges = scoped.clone().filter_map(|(proof, layout)| {
            use super::super::regions::scoped_proofs::Layout;
            (!matches!(layout, Some(Layout::CallerCaptureBinder))).then_some(&proof.facts)
        });
        let local_ranges = self
            .contracts
            .local_annotation_facts
            .iter()
            .flat_map(|ranges| ranges.iter());
        let mut annotation_ranges = local_ranges.clone().peekable();
        let mut proof_facts = proof_ranges.clone().peekable();
        let facts = const_arguments
            .into_iter()
            .flat_map(|evidence| &evidence.facts)
            .chain(
                self.regions
                    .iter()
                    .enumerate()
                    .filter_map(move |(index, fact)| {
                        let index = index as u32;
                        let local_annotation = contains_region_fact(&mut annotation_ranges, index)
                            && matches!(
                                fact,
                                RegionFact::Variable { .. }
                                    | RegionFact::Equal { .. }
                                    | RegionFact::AliasEqual { .. }
                            );
                        (!local_annotation
                            && (matches!(fact, RegionFact::Variable { .. })
                                || !contains_region_fact(&mut proof_facts, index)))
                        .then_some(fact)
                    }),
            );
        let mut proof_facts = proof_ranges.peekable();
        let local_facts =
            local_ranges
                .flat_map(std::clone::Clone::clone)
                .filter_map(move |index| {
                    let fact = &self.regions[index as usize];
                    (matches!(fact, RegionFact::Variable { .. })
                        || !contains_region_fact(&mut proof_facts, index))
                    .then_some(fact)
                });
        let early = self
            .contracts
            .callable_annotations
            .iter()
            .flat_map(|indices| indices.iter().map(|&index| &self.regions[index as usize]));
        for fact in early {
            fact.write(out)?;
        }
        for fact in local_facts.clone().chain(facts.clone()) {
            if matches!(fact, RegionFact::Variable { origin, .. } if !matches!(origin, RegionOrigin::CallableAnnotation))
            {
                fact.write(out)?;
            }
        }
        for fact in local_facts.chain(facts.clone()) {
            if matches!(
                fact,
                RegionFact::Equal { .. } | RegionFact::AliasEqual { .. }
            ) {
                fact.write(out)?;
            }
        }
        for fact in facts {
            if matches!(
                fact,
                RegionFact::Coercion { .. } | RegionFact::DiscardedRepeat { .. }
            ) {
                fact.write(out)?;
            }
        }
        let mut requirement_ranges = scoped.map(|(proof, _)| &proof.requirements).peekable();
        let requirements =
            const_arguments
                .into_iter()
                .flat_map(|evidence| &evidence.outlives)
                .chain(self.contracts.uses.iter().enumerate().filter_map(
                    move |(index, predicate)| {
                        let index = index as u32;
                        while requirement_ranges
                            .peek()
                            .is_some_and(|range| range.end <= index)
                        {
                            requirement_ranges.next();
                        }
                        (!requirement_ranges
                            .peek()
                            .is_some_and(|range| range.contains(&index)))
                        .then_some(predicate)
                    },
                ));
        // PA19 emits outlives requirements in their recorded order. The
        // extended trait view groups the region requirements first.
        if traits {
            for &(body, source, predicate) in requirements.clone() {
                if let Predicate::Region(longer, shorter) = predicate {
                    writeln!(
                        out,
                        "region-outlives body={body} source={source} longer={longer} shorter={shorter} pending"
                    )?;
                }
            }
        }
        for &(body, source, predicate) in requirements {
            match predicate {
                Predicate::Region(longer, shorter) if !traits => writeln!(
                    out,
                    "region-outlives body={body} source={source} longer={longer} shorter={shorter} pending"
                )?,
                Predicate::Type(ty, shorter) => writeln!(
                    out,
                    "type-outlives body={body} source={source} type={ty} shorter={shorter} pending"
                )?,
                _ => {}
            }
        }
        Ok(())
    }
}

fn contains_region_fact<'a>(
    ranges: &mut std::iter::Peekable<impl Iterator<Item = &'a std::ops::Range<u32>>>,
    index: u32,
) -> bool {
    while ranges.peek().is_some_and(|range| range.end <= index) {
        ranges.next();
    }
    ranges.peek().is_some_and(|range| range.contains(&index))
}

fn capability_name(capability: Capability) -> &'static str {
    match capability {
        Capability::Sized => "sized",
        Capability::Copy => "copy",
        Capability::Clone => "clone",
    }
}
