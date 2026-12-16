use super::super::store::{Abi, array_length};
use super::{
    Checker, DefId, Evaluation, ExpansionError, Primitive, ProductStorage, Result, Shape, Site,
    TypeId, Value, query,
};
use crate::names::{Key, Namespace};

mod aggregate;

impl Evaluation<'_, '_> {
    pub(super) fn const_type_info(&mut self, item: TypeId, site: Site) -> Result<Value> {
        let types = &self.checker.typed.types;
        let Shape::Item(_, signature, ..) = types.get(item) else {
            unreachable!()
        };
        let Shape::Function { result, .. } = types.get(signature) else {
            unreachable!()
        };
        let (ty, _) = self.pop_type_identity(site)?;
        let mut info = Info { eval: self, site };
        let key = (result, ty);
        if let Some(&value) = info
            .storage()
            .reflection
            .as_ref()
            .and_then(|values| values.descriptions.get(&key))
        {
            return Ok(value);
        }
        let (variant, [kind]) = info.record_schema(result)?;
        let value = info.kind(kind, ty)?;
        let value = info.pack(Some(variant), [value]);
        info.storage()
            .reflection
            .get_or_insert_with(Box::default)
            .descriptions
            .insert(key, value);
        Ok(value)
    }
}

struct Info<'a, 'b, 'g> {
    eval: &'a mut Evaluation<'b, 'g>,
    site: Site,
}

impl<'g> Info<'_, '_, 'g> {
    fn kind(&mut self, kind: TypeId, ty: TypeId) -> Result<Value> {
        match self.eval.checker.typed.types.get(ty) {
            Shape::Tuple(fields) => self.variant_record(kind, "Tuple", |this, [slice]| {
                let count = this.eval.checker.typed.types.lists.get(fields).len();
                if count != 0 {
                    this.eval.prepare_offset(ty)?;
                }
                let record = this.fields(slice, ty, 0, count, None)?;
                Ok([record])
            }),
            Shape::Array(element, words) => self.variant_record(kind, "Array", |this, [id, _]| {
                Ok([
                    this.identity(id, element)?,
                    Value::scalar(array_length(words).into()),
                ])
            }),
            Shape::Slice(element) => self.variant_record(kind, "Slice", |this, [id]| {
                Ok([this.identity(id, element)?])
            }),
            Shape::Aggregate(owner, nominal, regions, args) => {
                self.aggregate(kind, ty, owner, nominal, (regions, args))
            }
            Shape::Primitive(primitive) => self.primitive(kind, primitive),
            Shape::Reference(mutable, _, pointee) => {
                self.pointer(kind, "Reference", mutable, pointee)
            }
            Shape::Pointer(mutable, pointee) => self.pointer(kind, "Pointer", mutable, pointee),
            Shape::Function { .. } => self.function(kind, ty),
            Shape::Object(region, bounds) => self.object(kind, region, bounds),
            _ => self.unit_variant(kind, "Other"),
        }
    }

    fn primitive(&mut self, kind: TypeId, primitive: Primitive) -> Result<Value> {
        match primitive {
            Primitive::Bool => self.empty_variant_record(kind, "Bool"),
            Primitive::Char => self.empty_variant_record(kind, "Char"),
            Primitive::Str => self.empty_variant_record(kind, "Str"),
            Primitive::Integer(integer) => self.variant_record(kind, "Int", |_, [_, _]| {
                Ok([
                    Value::scalar(integer.width().into()),
                    Value::scalar(integer.is_signed().into()),
                ])
            }),
            Primitive::Float(float) => self.variant_record(kind, "Float", |_, [_]| {
                Ok([Value::scalar((float.hex_digits() * 4) as u128)])
            }),
        }
    }

    fn pointer(
        &mut self,
        kind: TypeId,
        name: &str,
        mutable: bool,
        pointee: TypeId,
    ) -> Result<Value> {
        self.variant_record(kind, name, |this, [id, _]| {
            Ok([this.identity(id, pointee)?, Value::scalar(mutable.into())])
        })
    }

    fn function(&mut self, kind: TypeId, ty: TypeId) -> Result<Value> {
        let Shape::Function {
            parameters,
            result,
            unsafe_,
            abi,
            variadic,
            ..
        } = self.eval.checker.typed.types.get(ty)
        else {
            unreachable!()
        };
        self.variant_record(
            kind,
            "FnPtr",
            |this, [_, abi_ty, inputs, output, _, _, _]| {
                let abi = match abi {
                    Abi::Rust => this.unit_variant(abi_ty, "ExternRust")?,
                    Abi::C | Abi::CUnwind => this.unit_variant(abi_ty, "ExternC")?,
                    _ => {
                        let (variant, [_]) = this.variant_schema(abi_ty, "Named")?;
                        let name = this.text(abi.name());
                        this.pack(Some(variant), [name])
                    }
                };
                let len = this.eval.checker.typed.types.lists.get(parameters).len();
                let inputs = this.slice(inputs, len, |this, id, index| {
                    let arg = this.eval.checker.typed.types.lists.get(parameters)[index];
                    this.identity(id, arg)
                })?;
                Ok([
                    Value::scalar(unsafe_.into()),
                    abi,
                    inputs,
                    this.identity(output, result)?,
                    Value::scalar(variadic.into()),
                    Value::scalar(0),
                    Value::scalar(u8::MAX.into()),
                ])
            },
        )
    }

    fn object(
        &mut self,
        kind: TypeId,
        region: super::super::store::Region,
        bounds: super::super::store::List,
    ) -> Result<Value> {
        use super::super::store::ObjectBound;
        let rows = self.eval.checker.typed.types.object_bound_list(bounds);
        let mut base = Vec::new();
        let mut markers = Vec::new();
        for &bound in rows {
            match bound {
                ObjectBound::Marker(_) => markers.push(bound),
                _ => base.push(bound),
            }
        }
        let principal = base
            .iter()
            .any(|bound| matches!(bound, ObjectBound::Principal(..)));
        self.variant_record(kind, "DynTrait", |this, [slice]| {
            let predicates = this.slice(
                slice,
                markers.len() + usize::from(principal),
                |this, predicate, index| {
                    let auto = !principal || index != 0;
                    let bounds = if auto {
                        std::slice::from_ref(&markers[index - usize::from(principal)])
                    } else {
                        &base
                    };
                    let checker = this.mutable_checker()?;
                    let bounds = checker.typed.types.intern_object_bounds(bounds);
                    let object = checker.typed.types.intern(Shape::Object(region, bounds));
                    this.record(predicate, |this, [trait_ty]| {
                        let value = this.record(trait_ty, |this, [id, _]| {
                            Ok([this.identity(id, object)?, Value::scalar(auto.into())])
                        })?;
                        Ok([value])
                    })
                },
            )?;
            Ok([predicates])
        })
    }

    fn identity(&mut self, ty: TypeId, reflected: TypeId) -> Result<Value> {
        self.eval.make_type_identity(self.site, ty, reflected)
    }

    fn mutable_checker(&mut self) -> Result<&mut Checker<'g>> {
        match &mut self.eval.checker {
            query::Access::Complete(checker) | query::Access::Query(checker) => Ok(checker),
            query::Access::Read(checker) => {
                Err(checker.error(self.site, "type reflection requires mutable type state"))
            }
        }
    }

    fn storage(&mut self) -> &mut ProductStorage {
        self.eval
            .products
            .storage(self.eval.active.is_empty() && !self.eval.retaining_promotion)
    }

    fn pack<const N: usize>(&mut self, variant: Option<u32>, fields: [Value; N]) -> Value {
        self.storage().pack(variant, fields.into_iter())
    }

    fn text(&mut self, contents: &str) -> Value {
        self.storage()
            .text_literal(contents.as_bytes(), Some(Primitive::Str.ty()))
    }

    fn slice(
        &mut self,
        ty: TypeId,
        count: usize,
        write: impl Fn(&mut Self, TypeId, usize) -> Result<Value>,
    ) -> Result<Value> {
        let types = &self.eval.checker.typed.types;
        let Shape::Reference(false, _, subject) = types.get(ty) else {
            return Err(self.schema_error());
        };
        let Shape::Slice(element) = types.get(subject) else {
            return Err(self.schema_error());
        };
        let count = u32::try_from(count).map_err(|_| self.schema_error())?;
        let shape = Shape::Array(element, [count, 0]);
        let array = if let Some(array) = types.find_shape(shape) {
            array
        } else {
            let types = &mut self.mutable_checker()?.typed.types;
            let array = types.intern(shape);
            types.publication_revision += 1;
            array
        };
        let fields = (0..count as usize)
            .map(|index| write(self, element, index))
            .collect::<Result<Vec<_>>>()?;
        let storage = self.storage();
        let value = storage.pack(None, fields.into_iter());
        Ok(storage.owned_reference(array, value))
    }

    fn record<const N: usize>(
        &mut self,
        ty: TypeId,
        write: impl FnOnce(&mut Self, [TypeId; N]) -> Result<[Value; N]>,
    ) -> Result<Value> {
        let (variant, fields) = self.record_schema(ty)?;
        let values = write(self, fields)?;
        Ok(self.pack(Some(variant), values))
    }

    fn unit_variant(&mut self, ty: TypeId, name: &str) -> Result<Value> {
        let (variant, []) = self.variant_schema(ty, name)?;
        Ok(Value::Variant(variant))
    }

    fn empty_variant_record(&mut self, ty: TypeId, name: &str) -> Result<Value> {
        self.variant_record(ty, name, |_, []| Ok([]))
    }

    fn variant_record<const N: usize>(
        &mut self,
        ty: TypeId,
        name: &str,
        write: impl FnOnce(&mut Self, [TypeId; N]) -> Result<[Value; N]>,
    ) -> Result<Value> {
        let (variant, [record]) = self.variant_schema(ty, name)?;
        let value = self.record(record, write)?;
        Ok(self.pack(Some(variant), [value]))
    }

    fn variant_schema<const N: usize>(
        &mut self,
        ty: TypeId,
        name: &str,
    ) -> Result<(u32, [TypeId; N])> {
        let checker = &*self.eval.checker;
        let Shape::Aggregate(def, nominal, ..) = checker.typed.types.get(ty) else {
            return Err(self.schema_error());
        };
        let graph = checker.graph;
        let scope = graph.def(def).members.ok_or_else(|| self.schema_error())?;
        let name = graph.names.find(name).ok_or_else(|| self.schema_error())?;
        let def = [Namespace::Value, Namespace::Type]
            .into_iter()
            .find_map(|namespace| {
                graph
                    .binding(Key {
                        scope,
                        name,
                        namespace,
                        context: 0,
                    })
                    .map(|binding| binding.def)
            })
            .ok_or_else(|| self.schema_error())?;
        let variant = self.variant_index(def)?;
        if self.eval.checker.typed.aggregates.variants[variant as usize].owner != nominal {
            return Err(self.schema_error());
        }
        Ok((variant, self.schema_fields(ty, variant)?))
    }

    fn variant_index(&mut self, def: DefId) -> Result<u32> {
        if !self
            .eval
            .checker
            .typed
            .aggregates
            .constructors
            .contains_key(&def)
            && self.eval.checker.graph.def(def).site.is_none()
        {
            let site = self.site;
            self.mutable_checker()?
                .demand_imported_declaration(def, site)?;
        }
        self.eval
            .checker
            .typed
            .aggregates
            .constructors
            .get(&def)
            .map(|&(_, variant)| variant)
            .ok_or_else(|| self.schema_error())
    }

    fn record_schema<const N: usize>(&mut self, ty: TypeId) -> Result<(u32, [TypeId; N])> {
        let Shape::Aggregate(_, nominal, ..) = self.eval.checker.typed.types.get(ty) else {
            return Err(self.schema_error());
        };
        let site = self.site;
        if let query::Access::Query(checker) | query::Access::Complete(checker) =
            &mut self.eval.checker
        {
            checker.require_nominal_fields(nominal, site)?;
            checker.prepare_const_value_fields(ty)?;
        }
        let info = &self.eval.checker.typed.aggregates.nominals[nominal as usize];
        if info.is_enum || info.is_union || info.variants.len() != 1 {
            return Err(self.schema_error());
        }
        let variant = info.variants.start;
        Ok((variant, self.schema_fields(ty, variant)?))
    }

    fn schema_fields<const N: usize>(&self, ty: TypeId, variant: u32) -> Result<[TypeId; N]> {
        let aggregates = &self.eval.checker.typed.aggregates;
        let fields = &aggregates.variants[variant as usize].fields;
        if fields.len() != N {
            return Err(self.schema_error());
        }
        let mut next = fields.start;
        Ok(std::array::from_fn(|_| {
            let ty = aggregates.field_type(ty, next);
            next += 1;
            ty
        }))
    }

    fn schema_error(&self) -> ExpansionError {
        self.eval
            .checker
            .error(self.site, "incorrect type reflection language item layout")
    }
}
