use super::{
    Checker, DeclarationReader, DefId, ExportTraits, Exports, Graph, HashMap, HashSet, Kind, List,
    Shape, Site, SpecializationSymbol, TypeEncoder, TypeId, TypedCrate, Types, ValueGraph,
    WireResult, Writer, constants, declarations, instances, read_predicates, read_predicates_for,
    regions, store, types, write_predicates, write_predicates_with_arguments,
    write_trait_predicates,
};
use crate::names::metadata::ItemRef;
use crate::names::metadata::wire_index;
use crate::syntax::BoundConst;
use declarations::generics::{Argument, ConstArgument};
use declarations::receivers::{Member, Owner, OwnerKind};
use declarations::traits::{Application, Dispatch, Schema};

const QUALIFIED_PARENTS: u32 = u32::MAX;
const TRAIT_DIAGNOSTIC: u32 = u32::MAX - 1;
// Existing implementation rows have only a binder count at this position.
const SPECIALIZING_IMPL: u32 = 1 << 31;
// Aggregate arguments use the value graph codec before the impl's predicates.
const IMPL_CONST_ARGUMENTS: u32 = 1 << 30;
const FOREIGN_UNWIND: u8 = 1 << 6;

#[derive(Default)]
pub(super) struct ConstArguments {
    values: Vec<(TypeId, u32)>,
    indices: HashMap<(TypeId, u32), u32>,
}

impl ConstArguments {
    fn collect(&mut self, types: &Types, arguments: List) -> WireResult<()> {
        for &argument in types.arguments.get(arguments) {
            if let Argument::Const(ConstArgument::Aggregate { ty, value }) = argument
                && let std::collections::hash_map::Entry::Vacant(entry) =
                    self.indices.entry((ty, value))
            {
                entry.insert(wire_index(self.values.len())?);
                self.values.push((ty, value));
            }
        }
        Ok(())
    }

    fn write_values(
        &self,
        typed: &TypedCrate,
        encoder: &mut TypeEncoder,
        out: &mut Writer,
    ) -> WireResult<()> {
        out.count(self.values.len())?;
        for &(ty, value) in &self.values {
            let value = typed
                .data
                .as_ref()
                .and_then(|data| data.arguments.get(value as usize))
                .copied()
                .ok_or("metadata const argument has no evaluated value")?;
            out.word(encoder.index(&typed.types, ty));
            typed.write_value_graph(constants::TypedValue { ty, value }, encoder, out, None)?;
        }
        Ok(())
    }

    fn write_argument(
        &self,
        argument: Argument,
        graph: &Graph,
        types: &Types,
        exports: &mut Exports,
        encoder: &mut TypeEncoder,
        out: &mut Writer,
    ) -> WireResult<()> {
        if let Argument::Const(ConstArgument::Aggregate { ty, value }) = argument {
            let index = self
                .indices
                .get(&(ty, value))
                .ok_or("metadata const argument has no value record")?;
            out.byte(4);
            out.word(*index);
            Ok(())
        } else {
            types::write_argument(out, graph, exports, argument, |ty| {
                Some(encoder.index(types, ty))
            })
        }
    }
}

#[derive(Default)]
pub(super) struct ImplMembers {
    pub(super) results: Box<[DefId]>,
    pub(super) methods: usize,
    pub(super) constants: usize,
}

pub(super) fn read_trait_application(
    input: &mut DeclarationReader<'_, '_>,
    typed: &mut TypedCrate,
) -> WireResult<Application> {
    let item = ItemRef::read(&mut input.row)?;
    let definition = input.item(item)?;
    if input.item_kind(definition) != Kind::Trait
        && input.graph.call_trait(definition).is_none()
        && input.graph.auto_marker(definition).is_none()
    {
        return Err("invalid metadata trait predicate identity");
    }
    read_application(definition, input, typed)
}

pub(super) fn write_application(
    application: Application,
    graph: &Graph,
    types: &Types,
    exports: &mut Exports,
    encoder: &mut TypeEncoder,
    out: &mut Writer,
    values: Option<&ConstArguments>,
) -> WireResult<()> {
    out.word(encoder.index(types, application.subject));
    let regions = types.region_lists.get(application.lifetimes);
    out.count(regions.len())?;
    for &region in regions {
        types::write_region(out, region)?;
    }
    let arguments = types.arguments.get(application.arguments);
    out.count(arguments.len())?;
    for &argument in arguments {
        if let Some(values) = values {
            values.write_argument(argument, graph, types, exports, encoder, out)?;
        } else {
            types::write_argument(out, graph, exports, argument, |ty| {
                Some(encoder.index(types, ty))
            })?;
        }
    }
    Ok(())
}

pub(super) fn read_application(
    definition: DefId,
    input: &mut DeclarationReader<'_, '_>,
    typed: &mut TypedCrate,
) -> WireResult<Application> {
    let subject = input.ty(typed)?;
    let regions = (0..input.row.count(1)?)
        .map(|_| types::read_region(&mut input.row))
        .collect::<WireResult<Vec<_>>>()?;
    let arguments = (0..input.row.count(1)?)
        .map(|_| input.argument(typed))
        .collect::<WireResult<Vec<_>>>()?;
    if input.graph.call_trait(definition).is_some()
        && (!regions.is_empty()
            || !matches!(arguments.as_slice(),
            [declarations::generics::Argument::Type(ty)]
                if matches!(typed.types.get(ty.concrete().ok_or("nonconcrete metadata argument")?), Shape::Tuple(_) | Shape::Function { .. })))
    {
        return Err("invalid metadata callable predicate arguments");
    }
    if input.graph.auto_marker(definition).is_some()
        && (!regions.is_empty() || !arguments.is_empty())
    {
        return Err("invalid metadata auto trait arguments");
    }
    Ok(Application {
        definition,
        subject,
        lifetimes: typed.types.region_lists.intern(&regions),
        arguments: typed.types.arguments.intern(&arguments),
    })
}

impl TypedCrate {
    pub(super) fn write_trait_alias(
        &self,
        graph: &Graph,
        def: DefId,
        exports: &mut Exports,
        encoder: &mut TypeEncoder,
        out: &mut Writer,
    ) -> WireResult<()> {
        let (self_def, clauses) = self
            .trait_alias_contract(def)
            .ok_or("trait alias has no checked metadata contract")?;
        exports.reference(graph, self_def).write(out);
        let subject =
            self.definitions[self_def.index()].ok_or("trait alias has no checked Self type")?;
        out.word(encoder.index(&self.types, subject));
        write_predicates(clauses, graph, self, exports, encoder, out)
    }

    pub(super) fn write_trait(
        &self,
        graph: &Graph,
        def: DefId,
        traits: &ExportTraits,
        exports: &mut Exports,
        encoder: &mut TypeEncoder,
        out: &mut Writer,
    ) -> WireResult<()> {
        let schema = self
            .traits
            .schemas
            .get(&def)
            .ok_or("trait has no checked metadata schema")?;
        self.write_generic_frame(graph, def, exports, encoder, out)?;
        exports.reference(graph, schema.self_def).write(out);
        let self_ty =
            self.definitions[schema.self_def.index()].ok_or("trait has no checked Self type")?;
        out.word(encoder.index(&self.types, self_ty));
        out.word(schema.lifetimes);
        out.byte(schema.unsafe_.into());
        out.byte(schema.auto.into());
        let parents = self
            .traits
            .supertraits
            .get(&def)
            .map_or(&[][..], Vec::as_slice);
        let has_qualified_parents = self
            .traits
            .const_qualifications
            .as_ref()
            .is_some_and(|qualifications| qualifications.parents.contains_key(&def));
        if let Some(options) = self
            .traits
            .diagnostics
            .as_ref()
            .and_then(|map| map.get(&def))
        {
            out.word(TRAIT_DIAGNOSTIC);
            options.write(out)?;
        }
        if has_qualified_parents {
            out.word(QUALIFIED_PARENTS);
        }
        out.count(parents.len())?;
        for &(site, parent) in parents {
            if has_qualified_parents {
                let qualifier = declarations::traits::source_const_bound(graph, site);
                out.byte(match qualifier {
                    BoundConst::None => 0,
                    BoundConst::Conditional => 1,
                    BoundConst::Always => 2,
                });
            }
            exports.reference(graph, parent.definition).write(out);
            write_application(parent, graph, &self.types, exports, encoder, out, None)?;
        }
        let predicates = self
            .associated
            .predicates
            .get(&def)
            .map_or(&[][..], Vec::as_slice);
        write_trait_predicates(def, predicates, graph, self, exports, encoder, out)?;
        let members = traits.members.get(&def).map_or(&[][..], Vec::as_slice);
        self.write_trait_members(graph, members, exports, encoder, out)?;
        let results = traits.results.get(&def).map_or(&[][..], Vec::as_slice);
        out.count(results.len())?;
        for &member in results {
            exports.reference(graph, member).write(out);
        }
        self.write_trait_constants(graph, def, exports, out)?;
        self.write_object_interface(graph, def, exports, out)?;
        Ok(())
    }

    fn write_trait_members(
        &self,
        graph: &Graph,
        members: &[Member],
        exports: &mut Exports,
        encoder: &mut TypeEncoder,
        out: &mut Writer,
    ) -> WireResult<()> {
        out.count(members.len())?;
        for member in members {
            if graph.def(member.def).kind != Kind::Function {
                return Err("trait member is outside the metadata profile");
            }
            exports.reference(graph, member.def).write(out);
            out.byte(member.receiver.is_some().into());
            if let Some((receiver, dereferences)) = member.receiver {
                out.word(encoder.index(&self.types, receiver));
                out.word(dereferences);
            }
        }
        Ok(())
    }

    pub(super) fn write_trait_impl(
        &self,
        graph: &Graph,
        (index, results, opaques): (u32, &[(DefId, DefId)], &[u32]),
        exports: &mut Exports,
        encoder: &mut TypeEncoder,
        out: &mut Writer,
    ) -> WireResult<()> {
        let implementation = self.traits.implementations[index as usize];
        let parent = self.traits.specialization_parent(implementation.owner);
        let predicates = self
            .associated
            .predicates
            .get(&implementation.owner)
            .map_or(&[][..], Vec::as_slice);
        let mut values = ConstArguments::default();
        values.collect(&self.types, implementation.application.arguments)?;
        if let Some(parent) = parent {
            values.collect(&self.types, parent.arguments)?;
        }
        for &(_, predicate) in predicates {
            let predicate = match predicate {
                regions::Predicate::ForAll(clause) => self.quantified(clause).predicate,
                predicate => predicate,
            };
            if let regions::Predicate::Trait(application) = predicate {
                values.collect(&self.types, application.arguments)?;
            }
        }
        let mut flags = implementation.universals;
        flags |= if parent.is_some() {
            SPECIALIZING_IMPL
        } else {
            0
        };
        flags |= if values.values.is_empty() {
            0
        } else {
            IMPL_CONST_ARGUMENTS
        };
        out.word(flags);
        if !values.values.is_empty() {
            values.write_values(self, encoder, out)?;
        }
        self.write_generic_frame(graph, implementation.owner, exports, encoder, out)?;
        write_application(
            implementation.application,
            graph,
            &self.types,
            exports,
            encoder,
            out,
            Some(&values),
        )?;
        if let Some(parent) = parent {
            exports.reference(graph, parent.owner).write(out);
            types::write_regions(out, &self.types, parent.lifetimes)?;
            let arguments = self.types.arguments.get(parent.arguments);
            out.count(arguments.len())?;
            for &argument in arguments {
                values.write_argument(argument, graph, &self.types, exports, encoder, out)?;
            }
        }
        write_predicates_with_arguments(
            predicates,
            graph,
            self,
            exports,
            encoder,
            out,
            Some(&values),
        )?;
        out.count(results.len())?;
        for &(member, definition) in results {
            exports.reference(graph, member).write(out);
            exports.reference(graph, definition).write(out);
        }
        self.write_impl_constants(graph, implementation.owner, exports, out)?;
        let methods = &self.traits.methods
            [implementation.methods.0 as usize..implementation.methods.1 as usize];
        out.count(methods.len())?;
        for method in methods {
            exports.reference(graph, method.declaration).write(out);
            exports.reference(graph, method.selected).write(out);
        }
        self.write_opaque_overrides(implementation.owner, opaques, encoder, out)?;
        Ok(())
    }

    pub(super) fn write_function_frame(
        &self,
        graph: &Graph,
        def: DefId,
        (portable, specialization, foreign_unwind): (bool, Option<SpecializationSymbol<'_>>, bool),
        exports: &mut Exports,
        encoder: &mut TypeEncoder,
        out: &mut Writer,
    ) -> WireResult<()> {
        let method = self.traits.method_traits.get(&def).copied();
        let features = self.target_features(def);
        let impl_owner = self.associated.trait_impl_method_owner(def);
        out.byte(
            u8::from(method.is_some())
                | (u8::from(self.tracks_caller(def)) << 1)
                | (u8::from(!features.is_empty()) << 2)
                | (u8::from(impl_owner.is_some()) << 3)
                | (u8::from(specialization.is_some()) << 4)
                | (u8::from(
                    specialization
                        .as_ref()
                        .is_some_and(|name| name.crate_relative),
                ) << 5)
                | (u8::from(foreign_unwind) << 6),
        );
        if !features.is_empty() {
            out.bits(features.bits());
        }
        if let Some((owner, self_def)) = method {
            exports.reference(graph, owner).write(out);
            exports.reference(graph, self_def).write(out);
        }
        if let Some(owner) = impl_owner {
            exports.reference(graph, owner).write(out);
        }
        if let Some(symbol) = specialization {
            out.string(symbol.spelling)?;
        }
        if let Some(template) = self.templates.get(&def) {
            self.write_generic_frame(graph, def, exports, encoder, out)?;
            let parameters = template.metadata_parameters(&self.templates);
            let own = self
                .export_generics
                .as_ref()
                .map_or(0, |generics| generics.range(def).len());
            if parameters.len() == own {
                out.word(0);
            } else {
                self.write_captured_frame(graph, parameters, exports, encoder, out)?;
            }
        } else if portable {
            self.write_generic_frame(graph, def, exports, encoder, out)?;
            out.word(0);
        }
        Ok(())
    }

    pub(super) fn write_captured_frame(
        &self,
        graph: &Graph,
        parameters: &[(DefId, u32)],
        exports: &mut Exports,
        encoder: &mut TypeEncoder,
        out: &mut Writer,
    ) -> WireResult<()> {
        out.count(parameters.len())?;
        for &(def, slot) in parameters {
            exports.reference(graph, def).write(out);
            out.word(slot);
            let ty = self.definitions[def.index()]
                .or_else(|| self.export_generics.as_ref()?.const_parameter(def))
                .ok_or("metadata captured parameter has no type")?;
            out.word(encoder.index(&self.types, ty));
        }
        Ok(())
    }
}

impl<'g> Checker<'g> {
    pub(super) fn read_trait_alias(
        &mut self,
        def: DefId,
        input: &mut DeclarationReader<'_, '_>,
    ) -> WireResult<()> {
        let self_def = input.next_item(Kind::SelfType)?;
        let subject = input.ty(&mut self.typed)?;
        if !matches!(self.typed.types.get(subject), Shape::Parameter(parameter, _) if parameter == self_def)
        {
            return Err("invalid metadata trait alias Self type");
        }
        self.typed.definitions[self_def.index()] = Some(subject);
        self.typed
            .types
            .parameter_origins
            .insert(self_def, (self_def, 0));
        let clauses = read_predicates(input, &mut self.typed)?;
        self.typed.import_trait_alias(def, self_def, clauses);
        Ok(())
    }

    pub(super) fn read_trait(
        &mut self,
        def: DefId,
        input: &mut DeclarationReader<'_, '_>,
    ) -> WireResult<()> {
        self.read_generic_frame(def, input)?;
        let self_def = input.next_item(Kind::SelfType)?;
        let subject = input.ty(&mut self.typed)?;
        if !matches!(self.typed.types.get(subject), Shape::Parameter(parameter, _) if parameter == self_def)
        {
            return Err("invalid metadata trait Self type");
        }
        self.typed.definitions[self_def.index()] = Some(subject);
        self.typed
            .types
            .parameter_origins
            .insert(self_def, (self_def, 0));
        let lifetimes = input.row.word()?;
        if lifetimes > 65_536 {
            return Err("metadata trait binder count is too large");
        }
        let unsafe_ = input.row.boolean()?;
        let auto = input.row.boolean()?;
        self.typed.traits.schemas.insert(
            def,
            Schema {
                self_def,
                lifetimes,
                unsafe_,
                auto,
                sized_self: self.typed.types.sized(subject),
            },
        );
        if lifetimes != 0 {
            self.typed.contracts.arities.insert(def, lifetimes);
        }
        self.record_trait_identity(def, subject, lifetimes)
            .map_err(|missing| missing.0)?;
        let parents = self.read_supertraits(def, subject, input)?;
        self.record_supertraits(def, subject, parents)
            .map_err(|missing| missing.0)?;
        let predicates = read_predicates_for(input, &mut self.typed, Some(def))?;
        self.typed.associated.predicates.insert(def, predicates);
        let first_method = self.typed.associated.members.len();
        let methods = self.read_trait_members(def, self_def, unsafe_, input)?;
        let mut members = (0..input.row.count(8)?)
            .map(|_| input.next_item(Kind::Alias))
            .collect::<WireResult<Vec<_>>>()?;
        members.sort_unstable();
        if members.windows(2).any(|members| members[0] == members[1]) {
            return Err("duplicate metadata associated result declaration");
        }
        let owner = Owner {
            self_def,
            kind: OwnerKind::Trait(def),
            unsafe_,
        };
        let constants = self.read_trait_constants(def, owner, input)?;
        self.read_object_interface(def, &members, first_method..first_method + methods, input)?;
        if methods != 0 || !members.is_empty() || constants != 0 {
            input.work.impl_members.insert(
                def,
                ImplMembers {
                    results: members.into_boxed_slice(),
                    methods,
                    constants,
                },
            );
        }
        Ok(())
    }

    fn read_supertraits(
        &mut self,
        def: DefId,
        subject: TypeId,
        input: &mut DeclarationReader<'_, '_>,
    ) -> WireResult<Vec<(Site, Application)>> {
        let mut count = input.row.word()?;
        if count == TRAIT_DIAGNOSTIC {
            let arity = 1 + self.generics.range(def).len();
            let options = super::super::attributes::TraitDiagnostic::read(&mut input.row, arity)?;
            self.typed
                .traits
                .diagnostics
                .get_or_insert_with(Box::default)
                .insert(def, options);
            count = input.row.word()?;
        }
        let has_qualified_parents = count == QUALIFIED_PARENTS;
        let count = if has_qualified_parents {
            input.row.count(21)?
        } else {
            input.row.bounded_count(count as usize, 20)?
        };
        let mut parents = Vec::with_capacity(count);
        for _ in 0..count {
            let qualifier = if has_qualified_parents {
                match input.row.byte()? {
                    0 => BoundConst::None,
                    1 => BoundConst::Conditional,
                    2 => BoundConst::Always,
                    _ => return Err("invalid metadata supertrait qualification"),
                }
            } else {
                BoundConst::None
            };
            let application = read_trait_application(input, &mut self.typed)?;
            if application.subject != subject {
                return Err("metadata supertrait application has the wrong Self type");
            }
            if !matches!(qualifier, BoundConst::None) {
                if !self.graph.policy_flag(
                    application.definition,
                    crate::names::api_policy::CONST_TRAIT,
                ) {
                    return Err("metadata const supertrait must name a const trait");
                }
                self.typed
                    .traits
                    .const_qualifications
                    .get_or_insert_with(Box::default)
                    .record_parent(def, application, qualifier);
            }
            parents.push((input.source, application));
        }
        Ok(parents)
    }

    fn read_trait_members(
        &mut self,
        def: DefId,
        self_def: DefId,
        unsafe_: bool,
        input: &mut DeclarationReader<'_, '_>,
    ) -> WireResult<usize> {
        let owner = wire_index(self.typed.associated.owners.len())?;
        self.typed.associated.owners.push(Owner {
            self_def,
            kind: OwnerKind::Trait(def),
            unsafe_,
        });
        let methods = input.row.count(9)?;
        for _ in 0..methods {
            let method = input.next_item(Kind::Function)?;
            let receiver = if input.row.boolean()? {
                Some((input.ty(&mut self.typed)?, input.row.word()?))
            } else {
                None
            };
            self.typed.associated.members.push(Member {
                def: method,
                owner,
                receiver,
            });
            let name = self.graph.def(method).name;
            if self
                .typed
                .traits
                .method_names
                .insert((def, name), method)
                .is_some()
            {
                return Err("duplicate metadata trait member");
            }
        }
        Ok(methods)
    }

    pub(super) fn read_trait_impl(
        &mut self,
        header: &crate::names::metadata::ImplRow,
        members: &ImplMembers,
        input: &mut DeclarationReader<'g, '_>,
    ) -> WireResult<()> {
        let owner = header.owner;
        let def = header.definition;
        let negative = self
            .graph
            .policy_flag(owner, crate::names::api_policy::NEGATIVE);
        let flags = input.row.word()?;
        let specializing = flags & SPECIALIZING_IMPL != 0;
        if negative && specializing {
            return Err("metadata negative implementation cannot specialize");
        }
        let universals = flags & !(SPECIALIZING_IMPL | IMPL_CONST_ARGUMENTS);
        if universals > 65_536 {
            return Err("metadata implementation binder count is too large");
        }
        if flags & IMPL_CONST_ARGUMENTS != 0 {
            let values = (0..input.row.count(4)?)
                .map(|_| {
                    let ty = input.ty(&mut self.typed)?;
                    ValueGraph::read(ty, input, &mut self.typed)
                })
                .collect::<WireResult<Vec<_>>>()?;
            // Intern products after their nominal variants and fields load.
            // Predicate selection can then compare ordinary const IDs.
            self.finish_imports(input.work)?;
            let mut products = HashSet::default();
            let mut arguments = Vec::with_capacity(values.len());
            for graph in values {
                for ty in graph.product_types() {
                    if matches!(self.typed.types.get(ty), Shape::Aggregate(..))
                        && products.insert(ty)
                    {
                        self.prepare_const_value_fields(ty)
                            .map_err(|_| "invalid metadata const argument field application")?;
                    }
                }
                arguments.push(self.typed.import_const_argument(&graph)?);
            }
            input.const_arguments = Some(arguments.into_boxed_slice());
        }
        self.read_generic_frame(owner, input)?;
        let goal = read_application(def, input, &mut self.typed)?;
        let lifetimes = match self.typed.traits.schemas.get(&def) {
            Some(schema) => schema.lifetimes,
            None if self.graph.auto_marker(def).is_some() => 0,
            None => return Err("metadata impl trait has no schema"),
        };
        let types = &self.typed.types;
        if types.region_lists.get(goal.lifetimes).len() != lifetimes as usize
            || types.arguments.get(goal.arguments).len() != self.generics.range(def).len()
        {
            return Err("metadata impl arguments disagree with its trait");
        }
        if super::implementations::impl_head(types.get(goal.subject))
            .unwrap_or(crate::names::metadata::ImplHead::Blanket)
            != header.head
        {
            return Err("metadata impl subject disagrees with its index");
        }
        self.typed.definitions[owner.index()] = Some(goal.subject);
        if universals != 0 {
            self.typed.contracts.arities.insert(owner, universals);
        }
        if specializing {
            let parent = input.next_item(Kind::SelfType)?;
            if parent == owner {
                return Err("metadata implementation specializes itself");
            }
            let lifetimes = types::read_regions(&mut input.row, &mut self.typed.types)?;
            let arguments = (0..input.row.count(1)?)
                .map(|_| input.argument(&mut self.typed))
                .collect::<WireResult<Vec<_>>>()?;
            let arguments = self.typed.types.arguments.intern(&arguments);
            let parent =
                declarations::traits::projections::Selection::new(parent, arguments, lifetimes);
            self.typed
                .traits
                .specialization
                .get_or_insert_with(Box::default)
                .parents
                .insert(owner, parent);
        }
        let predicates = read_predicates_for(input, &mut self.typed, Some(owner))?;
        self.restore_impl_parameter_plan(
            owner,
            input.source,
            (goal.subject, Some(goal)),
            &predicates,
        )
        .map_err(|_| "metadata impl predicates cannot determine its parameters")?;
        if !predicates.is_empty() {
            self.typed.associated.predicates.insert(owner, predicates);
        }
        let count = input.row.count(16)?;
        let result_count = if negative { 0 } else { members.results.len() };
        if count > result_count || !specializing && count != result_count {
            return Err("metadata impl result count disagrees with its trait");
        }
        if count != 0 {
            let results = self.typed.traits.results.get_or_insert_with(Box::default);
            for _ in 0..count {
                let member = input.next_item(Kind::Alias)?;
                let definition = input.next_item(Kind::Alias)?;
                if members.results.binary_search(&member).is_err() {
                    return Err("metadata impl result belongs to a different trait");
                }
                if results
                    .families
                    .as_ref()
                    .is_some_and(|families| families.members.contains_key(&member))
                {
                    input
                        .work
                        .family_overrides
                        .push((owner, member, definition));
                }
                if !results.import_definition(owner, member, definition) {
                    return Err("duplicate metadata associated result definition");
                }
            }
        }
        self.read_impl_constants(
            def,
            owner,
            if negative { 0 } else { members.constants },
            input,
        )?;
        if self.is_auto_trait(def) {
            self.reserve_auto_trait_cache();
        }
        self.reserve_trait_subject_shape(owner, goal.subject);
        self.index_trait_header(owner, goal, universals, input.source)
            .map_err(|_| "conflicting metadata trait implementation")?;
        let methods = &mut self.typed.traits.methods;
        let first = methods.len();
        let count = input.row.count(16)?;
        if count != if negative { 0 } else { members.methods } {
            return Err("metadata impl method count disagrees with its trait");
        }
        for _ in 0..count {
            let declaration = input.next_item(Kind::Function)?;
            let selected = input.next_item(Kind::Function)?;
            let name = self.graph.def(declaration).name;
            if self.typed.traits.method_names.get(&(def, name)) != Some(&declaration) {
                return Err("metadata impl method belongs to a different trait");
            }
            methods.push(Dispatch {
                declaration,
                selected,
            });
        }
        methods[first..].sort_unstable_by_key(|method| method.declaration);
        if methods[first..]
            .windows(2)
            .any(|pair| pair[0].declaration == pair[1].declaration)
        {
            return Err("duplicate metadata impl method");
        }
        self.typed
            .traits
            .implementations
            .last_mut()
            .ok_or("missing trait implementation")?
            .methods = (wire_index(first)?, wire_index(methods.len())?);
        if !input.row.finished() {
            self.read_opaque_overrides(def, owner, input)?;
        }
        Ok(())
    }

    pub(super) fn read_function_frame(
        &mut self,
        def: DefId,
        input: &mut DeclarationReader<'_, '_>,
        generic_body: bool,
        native_symbol: bool,
    ) -> WireResult<()> {
        let flags = input.row.byte()?;
        if flags & !(0x3f | FOREIGN_UNWIND) != 0 || flags & 0x09 == 0x09 || flags & 0x30 == 0x20 {
            return Err("invalid metadata function frame flags");
        }
        if flags & FOREIGN_UNWIND != 0 {
            let signature =
                self.typed.definitions[def.index()].ok_or("missing metadata definition type")?;
            if !native_symbol
                || generic_body
                || flags & 9 != 0
                || !matches!(self.typed.types.get(signature), Shape::Function { abi, .. }
                    if abi.is_ffi_unwind())
            {
                return Err("invalid metadata foreign unwind declaration");
            }
            self.typed
                .imported_foreign_unwind
                .get_or_insert_with(Box::default)
                .insert(def);
        }
        if flags & 4 != 0 {
            self.read_target_features(def, input)?;
            if self.typed.target_features(def).implicit_safety()
                && !matches!(
                    self.typed.types.get(
                        self.typed.definitions[def.index()]
                            .ok_or("missing metadata definition type")?
                    ),
                    Shape::Function { unsafe_: true, .. }
                )
            {
                return Err("invalid metadata safety for a target-feature function");
            }
        }
        let method = flags & 1 != 0;
        if flags & 2 != 0 {
            if !matches!(
                self.typed.definitions[def.index()].map(|ty| self.typed.types.get(ty)),
                Some(Shape::Function {
                    abi: store::Abi::Rust,
                    ..
                })
            ) {
                return Err("metadata caller tracking requires the Rust ABI");
            }
            self.typed.set_caller_tracking(def);
            if let Some(intrinsic) = self.caller_intrinsic {
                input.work.demand(intrinsic);
            }
        }
        if method {
            let owner = input.next_item(Kind::Trait)?;
            let self_def = input.next_item(Kind::SelfType)?;
            self.typed
                .traits
                .method_traits
                .insert(def, (owner, self_def));
        }
        if flags & 8 != 0 {
            let owner = input.next_item(Kind::SelfType)?;
            if self
                .graph
                .metadata
                .as_ref()
                .and_then(|metadata| metadata.locate(owner))
                .is_none_or(|(krate, _)| krate != input.krate)
                || self.inherent.methods.insert(def, owner).is_some()
            {
                return Err("invalid metadata implementation method owner");
            }
        }
        if flags & 16 != 0 {
            let symbol = input.row.string()?;
            if !generic_body
                || native_symbol
                || symbol.is_empty()
                || !crate::names::native_symbol::lowir_token(symbol)
            {
                return Err("invalid metadata specialization symbol");
            }
            // This name belongs to a client-owned specialization. It does
            // not advertise a callable native definition in the provider.
            let symbol = if flags & 32 != 0 {
                let prefix = input.work.artifact(input.krate).symbol_prefix();
                format!("{prefix}{symbol}").into_boxed_str()
            } else {
                symbol.into()
            };
            self.typed.imported_specialization_names.insert(def, symbol);
        }
        let intrinsic = self
            .graph
            .source_intrinsic(def)
            .filter(|operation| operation.direct());
        let async_drop = self
            .graph
            .role(crate::names::source_bindings::Role::AsyncDropInPlace)
            == Some(def);
        if generic_body
            || method
            || intrinsic.is_some_and(crate::names::source_bindings::SourceIntrinsic::has_parameters)
            || async_drop
        {
            self.read_generic_frame(def, input)?;
            let count = input.row.count(16)?;
            let formals = if count == 0 {
                self.generics.parameters[self.generics.range(def)]
                    .iter()
                    .map(|param| param.def)
                    .collect()
            } else {
                self.read_captured_frame(count, input)?
            };
            let template = instances::Template::new(formals.into_iter());
            if native_symbol
                && generic_body
                && template.has_parameters()
                && !input.work.artifact(input.krate).is_source_provider()
            {
                return Err("invalid native symbol in metadata");
            }
            self.typed.templates.insert(def, template);
        } else if !native_symbol && intrinsic.is_none() {
            return Err("metadata function has neither a native symbol nor a template");
        }
        Ok(())
    }

    pub(super) fn read_captured_frame(
        &mut self,
        count: usize,
        input: &mut DeclarationReader<'_, '_>,
    ) -> WireResult<Vec<DefId>> {
        let mut parameters = vec![None; count];
        for _ in 0..count {
            let item = ItemRef::read(&mut input.row)?;
            let def = input.item(item)?;
            if !matches!(self.graph.def(def).kind, Kind::Generic | Kind::SelfType) {
                return Err("invalid metadata captured parameter identity");
            }
            let slot = input.row.word()? as usize;
            let parameter = parameters
                .get_mut(slot)
                .ok_or("metadata capture index out of bounds")?;
            if parameter.replace(def).is_some() {
                return Err("duplicate metadata capture index");
            }
            let ty = input.ty(&mut self.typed)?;
            if self.typed.definitions[def.index()].is_some_and(|old| old != ty) {
                return Err("conflicting metadata captured parameter type");
            }
            self.typed.definitions[def.index()] = Some(ty);
        }
        parameters
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or("metadata capture frame is incomplete")
    }
}
