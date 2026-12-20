use crate::fasthash::HashSet;

use super::{
    Checker, DeclarationReader, DefId, Exports, Graph, ImportWork, Kind, List, Shape, TypeEncoder,
    TypeId, TypedCrate, Types, WireResult, Writer, declarations, read_predicates, types,
    write_predicates,
};
use declarations::generics::Argument;
use declarations::receivers::{Owner, OwnerKind};
use declarations::traits::{
    Dispatch,
    constants::{ConstantDispatch, ConstantImpl, ConstantUse},
};

impl TypedCrate {
    pub(super) fn write_inherent_owner_frame(
        &self,
        graph: &Graph,
        def: DefId,
        exports: &mut Exports,
        encoder: &mut TypeEncoder,
        out: &mut Writer,
    ) -> WireResult<()> {
        let ty = self.definitions[def.index()].ok_or("inherent owner has no checked type")?;
        out.word(encoder.index(&self.types, ty));
        out.word(self.contracts.arities.get(&def).copied().unwrap_or(0));
        self.write_generic_frame(graph, def, exports, encoder, out)?;
        let predicates = self
            .associated
            .predicates
            .get(&def)
            .map_or(&[][..], Vec::as_slice);
        write_predicates(predicates, graph, self, exports, encoder, out)
    }

    pub(super) fn write_associated_constant(
        &self,
        graph: &Graph,
        def: DefId,
        exports: &mut Exports,
        out: &mut Writer,
    ) -> bool {
        let Some(owner) = self.traits.constant_owner(def) else {
            out.byte(0);
            return false;
        };
        let (tag, definition) = match owner.kind {
            OwnerKind::Trait(def) => (1, Some(def)),
            OwnerKind::TraitImpl(def) => (2, Some(def)),
            OwnerKind::Inherent => (3, None),
        };
        out.byte(tag);
        exports.reference(graph, owner.self_def).write(out);
        if let Some(definition) = definition {
            exports.reference(graph, definition).write(out);
        }
        out.byte(owner.unsafe_.into());
        out.word(self.contracts.arities.get(&def).copied().unwrap_or(0));
        true
    }

    pub(super) fn write_trait_constants(
        &self,
        graph: &Graph,
        def: DefId,
        exports: &mut Exports,
        out: &mut Writer,
    ) -> WireResult<()> {
        let members = self
            .traits
            .constants
            .as_ref()
            .map_or(&[][..], |facts| facts.trait_members(def));
        out.count(members.len())?;
        for &(member, default) in members {
            exports.reference(graph, member).write(out);
            out.byte(default.into());
        }
        Ok(())
    }

    pub(super) fn write_impl_constants(
        &self,
        graph: &Graph,
        owner: DefId,
        exports: &mut Exports,
        out: &mut Writer,
    ) -> WireResult<()> {
        let choices = self
            .traits
            .constants
            .as_ref()
            .map_or(&[][..], |facts| facts.implementations(owner));
        out.count(choices.len())?;
        for choice in choices {
            exports.reference(graph, choice.declaration).write(out);
            exports.reference(graph, choice.selected).write(out);
        }
        Ok(())
    }
}

impl Checker<'_> {
    pub(super) fn read_associated_constant(
        &mut self,
        def: DefId,
        initializer: bool,
        input: &mut DeclarationReader<'_, '_>,
    ) -> WireResult<bool> {
        let tag = input.row.byte()?;
        if tag == 0 {
            if initializer || self.typed.traits.constant_owner(def).is_some() {
                return Err("metadata initializer has no associated constant owner");
            }
            return Ok(false);
        }
        let self_def = input.next_item(Kind::SelfType)?;
        let kind = match tag {
            1 => OwnerKind::Trait(input.next_item(Kind::Trait)?),
            2 => OwnerKind::TraitImpl(input.next_item(Kind::Trait)?),
            3 => OwnerKind::Inherent,
            _ => return Err("invalid metadata constant owner"),
        };
        if !initializer && !matches!(kind, OwnerKind::Trait(_)) {
            return Err("metadata associated constant has no initializer");
        }
        let owner = Owner {
            self_def,
            kind,
            unsafe_: input.row.boolean()?,
        };
        let arity = input.row.word()?;
        if arity > 65_536 {
            return Err("metadata associated constant binder count is too large");
        }
        if arity != 0 {
            self.typed.contracts.arities.insert(def, arity);
        }
        let name = self.graph.def(def).name;
        if !self
            .typed
            .traits
            .constants
            .get_or_insert_with(Box::default)
            .record_owner(def, name, owner)
        {
            return Err("conflicting metadata associated constant owners");
        }
        Ok(true)
    }

    pub(super) fn read_inherent_owner_frame(
        &mut self,
        def: DefId,
        input: &mut DeclarationReader<'_, '_>,
    ) -> WireResult<()> {
        let ty = input.ty(&mut self.typed)?;
        let target = self.typed.types.get(ty);
        if !matches!(target, Shape::Aggregate(..)) {
            let artifact = input.work.artifact(input.krate);
            // An ordinary library can own an impl on its own trait object
            // without permission to add inherent methods to foreign types.
            let local_object = matches!(target, Shape::Object(_, bounds) if artifact.portable_bodies()
                && self.typed.types.object_principal(bounds)
                    .is_some_and(|principal| artifact.owns_definition(principal)));
            if !(local_object
                || artifact.is_source_provider()
                || artifact.has_foreign_inherent_frame()?)
                || !matches!(
                    target,
                    Shape::Object(..)
                        | Shape::Slice(_)
                        | Shape::Pointer(..)
                        | Shape::Primitive(_)
                        | Shape::Array(..)
                        | Shape::DependentArray(..)
                        | Shape::Never
                        | Shape::Tuple(_)
                        | Shape::Function { .. }
                )
            {
                return Err("invalid metadata inherent declaration receiver");
            }
        }
        self.typed.definitions[def.index()] = Some(ty);
        let arity = input.row.word()?;
        if arity > 65_536 {
            return Err("metadata inherent owner binder count is too large");
        }
        if arity != 0 {
            self.typed.contracts.arities.insert(def, arity);
        }
        self.read_generic_frame(def, input)?;
        let predicates = read_predicates(input, &mut self.typed)?;
        // A method call infers parameters that only a premise determines,
        // such as `W` in `impl<W, G: Gen<Output = W>> Block<G>`, from this plan.
        self.restore_impl_parameter_plan(def, input.source, (ty, None), &predicates)
            .map_err(|_| "metadata inherent impl predicates cannot determine its parameters")?;
        if !predicates.is_empty() {
            self.typed.associated.predicates.insert(def, predicates);
        }
        Ok(())
    }

    pub(super) fn finish_constant_headers(&mut self, work: &mut ImportWork<'_>) -> WireResult<()> {
        for (selected, owner, trait_def) in work.constant_overrides.drain(..) {
            if !self
                .typed
                .traits
                .constant_owner(selected)
                .is_some_and(|member| {
                    member.self_def == owner && member.kind == OwnerKind::TraitImpl(trait_def)
                })
            {
                return Err("metadata associated constant override belongs to a different impl");
            }
        }
        let mut seen = HashSet::default();
        for (nominal, member) in work.inherent_constants.drain(..) {
            let owner = self
                .typed
                .traits
                .constant_owner(member)
                .filter(|owner| owner.kind == OwnerKind::Inherent)
                .ok_or("invalid metadata inherent associated constant")?;
            let ty = self.typed.definitions[owner.self_def.index()]
                .ok_or("metadata inherent constant has no receiver")?;
            if declarations::receivers::inherent_head(
                self.graph,
                &self.typed.types,
                self.typed.types.get(ty),
            ) != Some(nominal)
                || !seen.insert((nominal, member))
            {
                return Err("duplicate or invalid metadata inherent associated constant");
            }
            let name = self.graph.def(member).name;
            self.typed
                .traits
                .constants
                .as_mut()
                .ok_or("missing associated constant table")?
                .import_inherent(&self.typed.types, nominal, name, member, ty);
        }
        Ok(())
    }

    pub(super) fn read_trait_constants(
        &mut self,
        def: DefId,
        owner: Owner,
        input: &mut DeclarationReader<'_, '_>,
    ) -> WireResult<usize> {
        let count = input.row.count(9)?;
        if count == 0 {
            return Ok(0);
        }
        let facts = self.typed.traits.constants.get_or_insert_with(Box::default);
        let mut members = Vec::with_capacity(count);
        let mut names = HashSet::with_capacity_and_hasher(count, crate::fasthash::Build);
        for _ in 0..count {
            let member = input.next_item(Kind::Const)?;
            let default = input.row.boolean()?;
            if default
                != input
                    .work
                    .flavor(member)
                    .is_some_and(crate::names::metadata::BodyFlavor::initializer)
            {
                return Err("metadata associated constant default disagrees with its declaration");
            }
            let name = self.graph.def(member).name;
            if !names.insert(name) || !facts.record_owner(member, name, owner) {
                return Err("duplicate or invalid metadata trait constant");
            }
            members.push((member, default));
        }
        members.sort_unstable_by_key(|&(member, _)| member);
        facts.import_trait_members(def, members);
        Ok(count)
    }

    pub(super) fn read_impl_constants(
        &mut self,
        definition: DefId,
        owner: DefId,
        expected: usize,
        input: &mut DeclarationReader<'_, '_>,
    ) -> WireResult<()> {
        let count = input.row.count(16)?;
        if count != expected {
            return Err("metadata impl constant count disagrees with its trait");
        }
        if count == 0 {
            return Ok(());
        }
        let facts = self
            .typed
            .traits
            .constants
            .as_mut()
            .ok_or("metadata impl trait has no constant inventory")?;
        let mut choices = Vec::with_capacity(count);
        for _ in 0..count {
            let declaration = input.next_item(Kind::Const)?;
            let selected = input.next_item(Kind::Const)?;
            let members = facts.trait_members(definition);
            let member = members
                .binary_search_by_key(&declaration, |&(member, _)| member)
                .map_err(|_| "metadata impl constant belongs to a different trait")?;
            if selected == declaration && !members[member].1
                || input
                    .work
                    .flavor(selected)
                    .is_none_or(|flavor| !flavor.initializer())
            {
                return Err("metadata impl constant has no initializer");
            }
            if selected != declaration {
                input
                    .work
                    .constant_overrides
                    .push((selected, owner, definition));
            }
            choices.push(Dispatch {
                declaration,
                selected,
            });
        }
        choices.sort_unstable_by_key(|choice| choice.declaration);
        if choices
            .windows(2)
            .any(|pair| pair[0].declaration == pair[1].declaration)
            || !facts.record_implementation(owner, choices)
        {
            return Err("duplicate metadata impl constant");
        }
        Ok(())
    }
}

pub(in crate::names::types) fn write_constant_operand(
    graph: &Graph,
    types: &Types,
    exports: &mut Exports,
    encoder: &mut TypeEncoder,
    out: &mut Writer,
    (declared, selected): (ConstantUse, Option<ConstantDispatch>),
) -> WireResult<()> {
    exports.reference(graph, declared.declaration).write(out);
    write_constant_arguments(
        graph,
        types,
        exports,
        encoder,
        out,
        (declared.lifetimes, declared.arguments),
    )?;
    out.byte(selected.is_some().into());
    if let Some(dispatch) = selected {
        let selected = dispatch.selected;
        exports.reference(graph, selected.declaration).write(out);
        write_constant_arguments(
            graph,
            types,
            exports,
            encoder,
            out,
            (selected.lifetimes, selected.arguments),
        )?;
        out.byte(dispatch.implementation.is_some().into());
        if let Some(implementation) = dispatch.implementation {
            exports.reference(graph, implementation.owner).write(out);
            write_constant_arguments(
                graph,
                types,
                exports,
                encoder,
                out,
                (implementation.lifetimes, implementation.arguments),
            )?;
            write_constant_arguments(
                graph,
                types,
                exports,
                encoder,
                out,
                (
                    implementation.trait_lifetimes,
                    implementation.trait_arguments,
                ),
            )?;
        }
    }
    Ok(())
}

fn write_constant_arguments(
    graph: &Graph,
    types: &Types,
    exports: &mut Exports,
    encoder: &mut TypeEncoder,
    out: &mut Writer,
    (lifetimes, arguments): (List, List),
) -> WireResult<()> {
    let lifetimes = types.region_lists.get(lifetimes);
    out.count(lifetimes.len())?;
    for &region in lifetimes {
        types::write_type_region(out, region)?;
    }
    let arguments = types.arguments.get(arguments);
    out.count(arguments.len())?;
    for &argument in arguments {
        types::write_argument(out, graph, exports, argument, |ty| {
            Some(encoder.index(types, ty))
        })?;
    }
    Ok(())
}

pub(in crate::names::types) fn read_constant_operand(
    input: &mut DeclarationReader<'_, '_>,
    typed: &mut TypedCrate,
    mut track_type: impl FnMut(TypeId),
) -> WireResult<(ConstantUse, Option<ConstantDispatch>)> {
    let mut arguments = |input: &mut DeclarationReader<'_, '_>, typed: &mut TypedCrate| {
        let lifetimes = (0..input.row.count(1)?)
            .map(|_| types::read_region(&mut input.row))
            .collect::<WireResult<Vec<_>>>()?;
        let arguments = (0..input.row.count(1)?)
            .map(|_| input.argument(typed))
            .collect::<WireResult<Vec<_>>>()?;
        for &argument in &arguments {
            if let Argument::Type(ty) = argument {
                track_type(ty.resolved_type().map_err(|missing| missing.0)?);
            }
        }
        Ok((
            typed.types.region_lists.intern(&lifetimes),
            typed.types.arguments.intern(&arguments),
        ))
    };
    let mut read_use = |input: &mut DeclarationReader<'_, '_>, typed: &mut TypedCrate| {
        let declaration = input.next_item(Kind::Const)?;
        let (lifetimes, arguments) = arguments(input, typed)?;
        Ok(ConstantUse {
            declaration,
            lifetimes,
            arguments,
        })
    };
    let declared = read_use(input, typed)?;
    let dispatch = if input.row.boolean()? {
        let selected = read_use(input, typed)?;
        let implementation = if input.row.boolean()? {
            let owner = input.next_item(Kind::SelfType)?;
            let (lifetimes, applied) = arguments(input, typed)?;
            let (trait_lifetimes, trait_arguments) = arguments(input, typed)?;
            Some(ConstantImpl {
                owner,
                arguments: applied,
                lifetimes,
                trait_arguments,
                trait_lifetimes,
            })
        } else {
            None
        };
        Some(ConstantDispatch {
            selected,
            implementation,
        })
    } else {
        None
    };
    Ok((declared, dispatch))
}
