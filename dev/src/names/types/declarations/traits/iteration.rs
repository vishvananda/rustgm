use crate::names::external::{IteratorTrait, RANGE_WIDTHS};
use crate::names::types::FactResult;
use crate::source::Missing;

use super::{
    Abi, Application, Argument, Checker, DefId, Graph, List, Predicate, Primitive, Region, Schema,
    Shape, Site, TypeId, Types, instances,
};

mod collections;

impl Checker<'_> {
    pub(in crate::names::types) fn generator_iterator(&self, definition: DefId) -> bool {
        self.typed.generator_contract.is_some()
            && self
                .graph
                .role(crate::names::source_bindings::Role::Iterator)
                == Some(definition)
    }

    pub(in crate::names::types) fn builtin_iteration_member(
        &self,
        member: DefId,
        item: TypeId,
        cursor: TypeId,
    ) -> Option<TypeId> {
        if matches!(self.typed.types.get(cursor), Shape::Generator(..)) {
            return self
                .typed
                .generator_contract
                .filter(|contract| contract.item == member)
                .map(|_| item);
        }
        self.graph.iteration_member(member, item, cursor)
    }

    pub(in crate::names::types::declarations) fn reserve_clone_hook(
        &mut self,
    ) -> std::result::Result<(), Missing> {
        let Some(&header) = self.graph.clone_hook.as_deref() else {
            return Ok(());
        };
        let clone = IteratorTrait {
            definition: header.definition,
            subject: header.subject,
            method: header.method,
            item: header.subject,
        };
        let identity = self.reserve_iterator_trait(clone, &[], true)?;
        let region = Region::Bound { depth: 0, index: 0 };
        let receiver = self
            .typed
            .types
            .intern(Shape::Reference(false, region, identity.subject));
        self.reserve_iterator_method(clone, receiver, identity.subject, 1)?;
        let cursor = self
            .typed
            .types
            .parameter(header.cursor_parameter, true, false, false);
        let receiver = self
            .typed
            .types
            .intern(Shape::Reference(false, region, cursor));
        self.reserve_iterator_callable(
            header.cursor_clone,
            header.cursor_parameter,
            receiver,
            cursor,
            1,
        );
        Ok(())
    }

    pub(in crate::names::types::declarations) fn reserve_iteration(
        &mut self,
    ) -> std::result::Result<(), Missing> {
        let Some(&(header, source)) = self.graph.iteration.as_deref() else {
            return Ok(());
        };
        let iterator =
            self.reserve_iterator_trait(header.iterator, &[header.iterator.item], false)?;
        let conversion = self.reserve_iterator_trait(
            header.into_iterator,
            &[header.into_iterator.item, header.into_iter],
            true,
        )?;
        let item = self.typed.definition_type(header.iterator.item)?;
        let into_iter = self.typed.definition_type(header.into_iter)?;
        let converted_item = self.typed.definition_type(header.into_iterator.item)?;
        let option = self
            .graph
            .external_option
            .as_ref()
            .ok_or(Missing("iterator option type"))?
            .0;
        let option = self.typed.definition_type(option.definition)?;
        let types = &mut self.typed.types;
        let Shape::Aggregate(option_def, nominal, lifetimes, _) = types.get(option) else {
            return Err(Missing("expected library iteration type"));
        };
        let args = types.arguments.intern(&[item.into()]);
        let result = types.intern(Shape::Aggregate(option_def, nominal, lifetimes, args));
        let receiver = types.intern(Shape::Reference(
            true,
            Region::Bound { depth: 0, index: 0 },
            iterator.subject,
        ));
        let converted_iterator = Application {
            subject: into_iter,
            ..iterator
        };
        let next_item = types.formal_projection(
            header.iterator.item,
            converted_iterator,
            (List::EMPTY, List::EMPTY),
        )?;
        self.typed.traits.results_mut()?.record_library_contract(
            header.into_iter,
            vec![
                (source, Predicate::Trait(converted_iterator)),
                (source, Predicate::ProjectionEq(next_item, converted_item)),
            ],
        );
        self.reserve_iterator_method(header.iterator, receiver, result, 1)?;
        self.reserve_iterator_method(header.into_iterator, conversion.subject, into_iter, 0)?;
        let identity = self
            .typed
            .types
            .parameter(header.identity_parameter, true, false, false);
        self.typed.definitions[header.identity_parameter.index()] = Some(identity);
        self.reserve_iterator_callable(
            header.identity,
            header.identity_parameter,
            identity,
            identity,
            0,
        );

        let referent = self
            .typed
            .types
            .parameter(header.reference_parameter, false, false, false);
        self.typed.definitions[header.reference_parameter.index()] = Some(referent);
        let types = &mut self.typed.types;
        let referent_iterator = Application {
            subject: referent,
            ..iterator
        };
        let item = types.formal_projection(
            header.iterator.item,
            referent_iterator,
            (List::EMPTY, List::EMPTY),
        )?;
        let arguments = types.arguments.intern(&[item.into()]);
        let result = types.intern(Shape::Aggregate(option_def, nominal, lifetimes, arguments));
        let inner = types.intern(Shape::Reference(true, Region::Erased, referent));
        let receiver = types.intern(Shape::Reference(
            true,
            Region::Bound { depth: 0, index: 0 },
            inner,
        ));
        self.reserve_iterator_callable(
            header.reference_next,
            header.reference_parameter,
            receiver,
            result,
            1,
        );
        self.reserve_range_iterator((option_def, nominal, lifetimes))?;
        self.reserve_slice_iteration()?;
        Ok(())
    }

    fn reserve_range_iterator(
        &mut self,
        (option, nominal, lifetimes): (DefId, u32, List),
    ) -> std::result::Result<(), Missing> {
        let Some(&(range, _)) = self.graph.range.as_deref() else {
            return Ok(());
        };
        let template = self.typed.definition_type(range.definition)?;
        let types = &mut self.typed.types;
        let Shape::Aggregate(def, index, _, _) = types.get(template) else {
            return Err(Missing("expected library range iterator type"));
        };
        for (width, method) in RANGE_WIDTHS.into_iter().zip(range.methods) {
            let element = Primitive::Integer(width).ty();
            let args = types.arguments.intern(&[element.into()]);
            let range_ty = types.intern(Shape::Aggregate(def, index, List::EMPTY, args));
            self.typed.definitions[method.owner.index()] = Some(range_ty);
            self.typed.definitions[method.item.index()] = Some(element);
            let receiver = types.intern(Shape::Reference(
                true,
                Region::Bound { depth: 0, index: 0 },
                range_ty,
            ));
            let result = types.intern(Shape::Aggregate(option, nominal, lifetimes, args));
            let parameters = types.lists.intern(&[receiver]);
            let signature = types.intern(Shape::Function {
                binders: 1,
                parameters,
                result,
                unsafe_: false,
                abi: Abi::Rust,
                variadic: false,
            });
            let item = types.intern(Shape::Item(
                method.next,
                signature,
                List::EMPTY,
                List::EMPTY,
            ));
            self.typed.definitions[method.next.index()] = Some(item);
            self.typed
                .templates
                .insert(method.next, instances::Template::new(std::iter::empty()));
        }
        Ok(())
    }

    fn reserve_iterator_callable(
        &mut self,
        method: DefId,
        subject: DefId,
        receiver: TypeId,
        result: TypeId,
        binders: u32,
    ) {
        let types = &mut self.typed.types;
        // Synthetic iterator methods have no source declaration to record
        // the formal parameter's position for the type inspector.
        types
            .parameter_origins
            .entry(subject)
            .or_insert((method, 0));
        let parameters = types.lists.intern(&[receiver]);
        let signature = types.intern(Shape::Function {
            binders,
            parameters,
            result,
            unsafe_: false,
            abi: Abi::Rust,
            variadic: false,
        });
        self.typed.definitions[method.index()] =
            Some(types.intern(Shape::Item(method, signature, List::EMPTY, List::EMPTY)));
        self.typed
            .templates
            .insert(method, instances::Template::new(std::iter::once(subject)));
    }

    fn reserve_iterator_trait(
        &mut self,
        header: IteratorTrait,
        members: &[DefId],
        sized: bool,
    ) -> FactResult<Application> {
        let IteratorTrait {
            definition,
            subject: self_def,
            ..
        } = header;
        let types = &mut self.typed.types;
        let subject = types.parameter(self_def, sized, false, false);
        types.parameter_origins.insert(self_def, (self_def, 0));
        self.typed.definitions[self_def.index()] = Some(subject);
        let identity = Application {
            definition,
            subject,
            lifetimes: List::EMPTY,
            arguments: List::EMPTY,
        };
        let traits = &mut self.typed.traits;
        traits.schemas.insert(
            definition,
            Schema {
                self_def,
                lifetimes: 0,
                unsafe_: false,
                auto: false,
                sized_self: types.sized(subject),
            },
        );
        traits.identities.insert(definition, identity);
        let results = traits.results.get_or_insert_with(Box::default);
        for &member in members {
            results.reserve_library_member(self.graph, types, definition, member, true);
            let ty = types.formal_projection(member, identity, (List::EMPTY, List::EMPTY))?;
            self.typed.definitions[member.index()] = Some(ty);
        }
        Ok(identity)
    }

    fn reserve_iterator_method(
        &mut self,
        header: IteratorTrait,
        receiver: TypeId,
        result: TypeId,
        binders: u32,
    ) -> std::result::Result<(), Missing> {
        let IteratorTrait {
            definition,
            subject,
            method,
            ..
        } = header;
        self.reserve_iterator_callable(method, subject, receiver, result, binders);
        let Shape::Item(_, signature, ..) =
            self.typed.types.get(self.typed.definition_type(method)?)
        else {
            return Err(Missing("expected library iterator method type"));
        };
        self.record_projected_signature(method, signature)?;
        let traits = &mut self.typed.traits;
        traits
            .method_names
            .insert((definition, self.graph.def(method).name), method);
        traits.method_traits.insert(method, (definition, subject));
        traits
            .library_methods
            .entry(definition)
            .or_default()
            .push((method, binders));
        Ok(())
    }
}

impl Graph {
    pub(in crate::names::types) fn iteration_trait(&self, definition: DefId) -> Option<bool> {
        let (header, _) = self.iteration.as_deref()?;
        if header.into_iterator.definition == definition {
            Some(true)
        } else if header.iterator.definition == definition {
            Some(false)
        } else {
            None
        }
    }

    pub(in crate::names::types) fn range_element(
        &self,
        types: &Types,
        range: TypeId,
    ) -> Option<TypeId> {
        let (header, _) = self.range.as_deref()?;
        let Shape::Aggregate(def, _, _, arguments) = types.get(range) else {
            return None;
        };
        if def != header.definition {
            return None;
        }
        let [Argument::Type(element)] = types.arguments.get(arguments) else {
            unreachable!()
        };
        element.concrete()
    }

    pub(in crate::names::types) fn range_next_method(
        &self,
        types: &Types,
        item: TypeId,
    ) -> Option<DefId> {
        let (range, _) = self.range.as_deref()?;
        let Shape::Primitive(Primitive::Integer(width)) = types.get(item) else {
            return None;
        };
        let index = RANGE_WIDTHS
            .iter()
            .position(|&candidate| candidate == width)?;
        Some(range.methods[index].next)
    }

    pub(in crate::names::types) fn iteration_member(
        &self,
        member: DefId,
        item: TypeId,
        cursor: TypeId,
    ) -> Option<TypeId> {
        let (header, _) = self.iteration.as_deref()?;
        if member == header.into_iter {
            Some(cursor)
        } else if member == header.iterator.item || member == header.into_iterator.item {
            Some(item)
        } else {
            None
        }
    }
}
