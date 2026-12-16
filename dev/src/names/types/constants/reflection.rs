use super::super::declarations::generics::Argument;
use super::super::layout::OffsetStep;
use super::super::store::{UNIT, array_length};
use super::{
    ConstantPointer, Evaluation, PointerAddress, Result, Sequence, Shape, Site, TypeId, Value,
    pop_value, query,
};
use crate::names::source_bindings::SourceIntrinsic;

impl Evaluation<'_, '_> {
    pub(super) fn const_reflection(
        &mut self,
        item: TypeId,
        source: Site,
        operation: SourceIntrinsic,
    ) -> Result<Value> {
        use SourceIntrinsic::{
            FieldActualIdentity, TypeIdentity, TypeIdentityEq, TypeIdentityField,
            TypeIdentityFields, TypeIdentitySize, TypeIdentityVariants, TypeIdentityVtable,
        };
        let types = &self.checker.typed.types;
        let Shape::Item(_, signature, arguments, _) = types.get(item) else {
            unreachable!()
        };
        let Shape::Function { result, .. } = types.get(signature) else {
            unreachable!()
        };
        match operation {
            TypeIdentity => {
                let [Argument::Type(reflected)] = types.arguments.get(arguments) else {
                    unreachable!()
                };
                self.make_type_identity(source, result, reflected.resolved_type()?)
            }
            TypeIdentityEq => {
                let right = self.pop_type_identity(source)?;
                let left = self.pop_type_identity(source)?;
                Ok(Value::scalar(u128::from(left.1 == right.1)))
            }
            TypeIdentitySize => {
                let (ty, _) = self.pop_type_identity(source)?;
                let value = if self.checker.typed.types.sized(ty) {
                    Some(Value::scalar(self.transfer_layout(ty)?.size.into()))
                } else {
                    None
                };
                self.reflection_option(source, result, value)
            }
            TypeIdentityVariants => {
                let (ty, _) = self.pop_type_identity(source)?;
                let crate_data = &self.checker.typed;
                let variants = match crate_data.types.get(ty) {
                    Shape::Aggregate(_, nominal, ..) => {
                        crate_data.aggregates.variants(nominal).len()
                    }
                    _ => 1,
                };
                Ok(Value::scalar(variants as u128))
            }
            TypeIdentityFields => {
                let variant = pop_value(&mut self.values)?.bits() as usize;
                let (ty, _) = self.pop_type_identity(source)?;
                Ok(Value::scalar(
                    self.reflected_field_count(source, ty, variant)? as u128,
                ))
            }
            FieldActualIdentity => {
                let (repr, _) = self.pop_type_identity(source)?;
                if let Some((base, step)) = self
                    .checker
                    .typed
                    .field_representation(self.checker.graph, repr)
                    && let query::Access::Complete(checker) | query::Access::Query(checker) =
                        &mut self.checker
                {
                    checker.prepare_reflected_field(source, base, step)?;
                }
                let field = self
                    .checker
                    .typed
                    .represented_field(self.checker.graph, repr)
                    .ok_or_else(|| {
                        self.checker
                            .error(source, "expected a field representing type")
                    })?;
                self.make_type_identity(source, result, field.ty)
            }
            TypeIdentityVtable => self.reflected_table(source, result),
            TypeIdentityField => self.reflected_field_identity(source, result),
            _ => unreachable!(),
        }
    }

    fn reflected_field_identity(&mut self, source: Site, result: TypeId) -> Result<Value> {
        let field = pop_value(&mut self.values)?.bits() as usize;
        let variant = pop_value(&mut self.values)?.bits() as usize;
        let (base, _) = self.pop_type_identity(source)?;
        if field >= self.reflected_field_count(source, base, variant)? {
            return Err(self
                .checker
                .error(source, "type reflection field index is out of bounds"));
        }
        let step = OffsetStep {
            variant: u32::try_from(variant)?,
            field: u32::try_from(field)?,
        };
        let checker = match &mut self.checker {
            query::Access::Complete(checker) | query::Access::Query(checker) => checker,
            query::Access::Read(checker) => {
                return Err(checker.error(source, "field reflection requires mutable type state"));
            }
        };
        let repr = checker.concrete_field_representation(source, base, step)?;
        self.make_type_identity(source, result, repr)
    }

    fn reflected_table(&mut self, source: Site, result: TypeId) -> Result<Value> {
        let (object, _) = self.pop_type_identity(source)?;
        let (concrete, _) = self.pop_type_identity(source)?;
        let checker = match &mut self.checker {
            query::Access::Complete(checker) | query::Access::Query(checker) => checker,
            query::Access::Read(checker) => {
                return Err(checker.error(source, "trait reflection requires mutable proof state"));
            }
        };
        if !checker.prove_reflected_table(source, concrete, object)? {
            return self.reflection_option(source, result, None);
        }
        let types = &checker.typed.types;
        let Shape::Aggregate(_, _, _, option) = types.get(result) else {
            unreachable!()
        };
        let [Argument::Type(metadata)] = types.arguments.get(option) else {
            unreachable!()
        };
        let payload = metadata.resolved_type()?;
        let value = self.build_vtable_metadata(source, payload, concrete, object)?;
        self.reflection_option(source, result, Some(value))
    }

    pub(super) fn make_type_identity(
        &mut self,
        source: Site,
        result: TypeId,
        reflected: TypeId,
    ) -> Result<Value> {
        let typed = &self.checker.typed;
        let reflected = typed.types.revealed(reflected).unwrap_or(reflected);
        let key = (result, reflected);
        let storage = self
            .products
            .storage(self.active.is_empty() && !self.retaining_promotion);
        if let Some(&value) = storage
            .reflection
            .as_ref()
            .and_then(|values| values.types.get(&key))
        {
            return Ok(value);
        }
        let digest = typed
            .type_digest(self.checker.graph, reflected)
            .ok_or_else(|| {
                self.checker
                    .error(source, "type identity requires a concrete type")
            })?;
        let ty_error = || {
            self.checker
                .error(source, "incorrect type identity language item layout")
        };
        let Shape::Aggregate(_, nominal, ..) = typed.types.get(result) else {
            return Err(ty_error());
        };
        let ranges = &typed.aggregates.nominals[nominal as usize].variants;
        if ranges.len() != 1 {
            return Err(ty_error());
        }
        let variant = ranges.start;
        let fields = &typed.aggregates.variants[variant as usize].fields;
        if fields.len() != 1 {
            return Err(ty_error());
        }
        let Shape::Array(word, length) = typed
            .types
            .get(typed.aggregates.field_type(result, fields.start))
        else {
            return Err(ty_error());
        };
        if array_length(length) != 2 || typed.types.get(word) != Shape::Pointer(false, UNIT) {
            return Err(ty_error());
        }
        let words = digest.map(|bits| {
            storage.pointer(ConstantPointer {
                address: PointerAddress::TypeIdentity { reflected, bits },
                metadata: 0,
            })
        });
        let array = storage.pack(None, words.into_iter());
        let value = storage.pack(Some(variant), [array].into_iter());
        storage
            .reflection
            .get_or_insert_with(Box::default)
            .types
            .insert(key, value);
        Ok(value)
    }

    pub(super) fn pop_type_identity(&mut self, source: Site) -> Result<(TypeId, [u64; 2])> {
        let value = pop_value(&mut self.values)?;
        let error = || {
            self.checker
                .error(source, "invalid or uninitialized type identity")
        };
        let Value::Product(id) = value else {
            return Err(error());
        };
        let (_, Sequence::Fields([Value::Product(array)])) = self.products.product(id) else {
            return Err(error());
        };
        let (_, Sequence::Fields([Value::Pointer(first), Value::Pointer(second)])) =
            self.products.product(*array)
        else {
            return Err(error());
        };
        let PointerAddress::TypeIdentity {
            reflected,
            bits: low,
        } = self.products.pointer(*first).address
        else {
            return Err(error());
        };
        let PointerAddress::TypeIdentity {
            reflected: second,
            bits: high,
        } = self.products.pointer(*second).address
        else {
            return Err(error());
        };
        let digest = [low, high];
        if reflected != second
            || self
                .checker
                .typed
                .type_digest(self.checker.graph, reflected)
                != Some(digest)
        {
            return Err(error());
        }
        Ok((reflected, digest))
    }

    fn reflected_field_count(&self, source: Site, ty: TypeId, variant: usize) -> Result<usize> {
        let typed = &self.checker.typed;
        let count = match typed.types.get(ty) {
            Shape::Aggregate(_, nominal, ..) => typed
                .aggregates
                .variants(nominal)
                .get(variant)
                .map(|variant| variant.fields.len()),
            Shape::Tuple(elements) if variant == 0 => Some(typed.types.lists.get(elements).len()),
            _ if variant == 0 => Some(0),
            _ => None,
        };
        count.ok_or_else(|| {
            self.checker
                .error(source, "type reflection variant index is out of bounds")
        })
    }

    fn reflection_option(
        &mut self,
        site: Site,
        result: TypeId,
        value: Option<Value>,
    ) -> Result<Value> {
        let typed = &self.checker.typed;
        let Shape::Aggregate(_, nominal, ..) = typed.types.get(result) else {
            unreachable!();
        };
        let mut variants = typed.aggregates.nominals[nominal as usize]
            .variants
            .clone()
            .filter(|&variant| {
                typed.aggregates.variants[variant as usize].fields.len()
                    == usize::from(value.is_some())
            });
        let variant = variants
            .next()
            .filter(|_| variants.next().is_none())
            .ok_or_else(|| {
                self.checker
                    .error(site, "incorrect Option language item layout")
            })?;
        Ok(self
            .products
            .storage(self.active.is_empty() && !self.retaining_promotion)
            .pack(Some(variant), value.into_iter()))
    }
}
