use super::super::layout::pointer::MetadataWord;
use super::super::store::UNIT;
use super::{
    ConstantPointer, Evaluation, PointerAddress, Result, Shape, Site, TypeId, Value, image,
    pop_value, query,
};

impl Evaluation<'_, '_> {
    pub(super) fn const_pointer_parts(
        &mut self,
        source: Site,
        item: TypeId,
        construct: bool,
    ) -> Result<Value> {
        let typed = &self.checker.typed;
        let Shape::Item(_, signature, ..) = typed.types.get(item) else {
            unreachable!()
        };
        let Shape::Function {
            parameters, result, ..
        } = typed.types.get(signature)
        else {
            unreachable!()
        };
        let parameters = typed.types.lists.get(parameters);
        if construct {
            let data_type = parameters[0];
            let metadata = self.const_pointer_metadata_type(source, result, parameters[1])?;
            let kind = self
                .checker
                .typed
                .raw_pointer_parts(self.checker.graph, data_type, result, metadata)
                .map_err(|error| self.checker.error(source, error))?;
            let word = pop_value(&mut self.values)?;
            let data = pop_value(&mut self.values)?;
            let address = match data {
                Value::Pointer(id) => self.products.pointer(id).address,
                Value::Reference(id) => PointerAddress::Referent(id),
                _ => {
                    return Err(self
                        .checker
                        .error(source, "raw pointer construction requires initialized data"));
                }
            };
            let metadata = match kind {
                MetadataWord::Thin => 0,
                MetadataWord::Length => word.bits() as u64,
                MetadataWord::Table(object) => self
                    .read_vtable_metadata(source, word, metadata, object)?
                    .index() as u64,
            };
            return Ok(self.constant_pointer(ConstantPointer { address, metadata }));
        }
        let pointer = parameters[0];
        let Shape::Pointer(_, pointee) = typed.types.get(pointer) else {
            unreachable!()
        };
        // The declaration proves the result equation. Its portable body may
        // still retain the projection while the instantiated pointee is known.
        let kind = typed.pointee_metadata_word(pointee).ok_or_else(|| {
            self.checker
                .error(source, "unsupported raw pointer metadata")
        })?;
        let data = pop_value(&mut self.values)?;
        match kind {
            MetadataWord::Thin => Ok(Value::scalar(0)),
            MetadataWord::Length => {
                let length = match data {
                    Value::Pointer(id) => self.products.pointer(id).metadata,
                    Value::Reference(_) => {
                        self.constant_length(self.dereference_place(source, data)?, source)?
                    }
                    _ => {
                        return Err(self
                            .checker
                            .error(source, "constant pointer has no initialized length"));
                    }
                };
                Ok(Value::scalar(length.into()))
            }
            MetadataWord::Table(object) => {
                let typed = &self.checker.typed;
                let concrete = match data {
                    Value::Pointer(id) => TypeId::new(self.products.pointer(id).metadata as usize),
                    Value::Reference(id) => self
                        .products
                        .referent(id)
                        .ty
                        .and_then(|ty| {
                            typed
                                .aggregates
                                .object_storage_source(&typed.types, ty, pointee)
                        })
                        .ok_or_else(|| {
                            self.checker
                                .error(source, "constant pointer has no initialized vtable")
                        })?,
                    _ => {
                        return Err(self
                            .checker
                            .error(source, "constant pointer has no initialized vtable"));
                    }
                };
                let metadata = self.const_pointer_metadata_type(source, pointer, result)?;
                self.build_vtable_metadata(source, metadata, concrete, object)
            }
        }
    }

    fn const_pointer_metadata_type(
        &mut self,
        site: Site,
        pointer: TypeId,
        metadata: TypeId,
    ) -> Result<TypeId> {
        match &mut self.checker {
            query::Access::Complete(checker) | query::Access::Query(checker) => {
                checker.normalize_pointer_metadata(site, pointer, metadata)
            }
            _ => Ok(metadata),
        }
    }

    pub(super) fn build_vtable_metadata(
        &mut self,
        source: Site,
        result: TypeId,
        concrete: TypeId,
        object: TypeId,
    ) -> Result<Value> {
        let key = (result, concrete, object);
        let temporary = self.active.is_empty() && !self.retaining_promotion;
        if let Some(&value) = self
            .products
            .storage(temporary)
            .reflection
            .as_ref()
            .and_then(|values| values.tables.get(&key))
        {
            return Ok(value);
        }
        let error = || {
            self.checker
                .error(source, "incorrect DynMetadata language item layout")
        };
        let word = self
            .checker
            .typed
            .types
            .find_shape(Shape::Pointer(false, UNIT))
            .ok_or_else(error)?;
        if self.transfer_layout(result)?.size != 8 {
            return Err(self
                .checker
                .error(source, "incorrect DynMetadata language item layout"));
        }
        let pointer = self.constant_pointer(ConstantPointer {
            address: PointerAddress::Vtable { concrete, object },
            metadata: 0,
        });
        let mut image = image::Image::new(8);
        image.write_pointer(0, 8, pointer, word);
        let value = self.decode_image(&image, 0, result, source, 0)?;
        self.products
            .storage(temporary)
            .reflection
            .get_or_insert_with(Box::default)
            .tables
            .insert(key, value);
        Ok(value)
    }

    fn read_vtable_metadata(
        &mut self,
        source: Site,
        word: Value,
        metadata: TypeId,
        expected: TypeId,
    ) -> Result<TypeId> {
        if self.transfer_layout(metadata)?.size != 8 {
            return Err(self
                .checker
                .error(source, "incorrect DynMetadata language item layout"));
        }
        let image = self.image_with_value(8, word, metadata, source)?;
        let error = || {
            self.checker.error(
                source,
                "raw pointer construction requires a matching vtable word",
            )
        };
        let Some(Value::Pointer(id)) = image
            .pointer(0, 8, |left, right| left == right)
            .map_err(|_| error())?
        else {
            return Err(error());
        };
        let PointerAddress::Vtable { concrete, object } = self.products.pointer(id).address else {
            return Err(error());
        };
        let typed = &self.checker.typed;
        let graph = self.checker.graph;
        if object != expected
            && typed
                .type_digest(graph, object)
                .is_none_or(|digest| typed.type_digest(graph, expected) != Some(digest))
        {
            return Err(error());
        }
        Ok(concrete)
    }
}
