use std::hash::BuildHasher;

use crate::arena_index::ArenaIndex;

use super::super::declarations::generics::ConstArgument;
use super::{
    Evaluation, HashMap, Result, Sequence, Shape, Site, TypeId, TypedCrate, Value, products, query,
};

#[derive(Debug, Eq, Hash, PartialEq)]
enum Node {
    Scalar([u8; 16]),
    Variant(u32),
    Fields(Option<u32>, Box<[u32]>),
    Repeat(u32, u64),
    Union {
        variant: u32,
        field: u32,
        value: u32,
    },
}

#[derive(Default)]
pub(in crate::names::types) struct ArgumentValues {
    nodes: Vec<Node>,
    ids: ArenaIndex<u32>,
    hash: crate::fasthash::Build,
    fields: usize,
}

impl TypedCrate {
    pub(in crate::names::types) fn import_const_argument(
        &mut self,
        graph: &super::super::metadata::ValueGraph,
    ) -> crate::names::metadata::WireResult<ConstArgument> {
        let mut products = products::Products::default();
        let value = graph.materialize(self, products.storage(false))?;
        if !matches!(value, Value::Product(_)) {
            return Err("metadata aggregate const argument has no product value");
        }
        let mut arguments = self.argument_values.take().unwrap_or_default();
        let id = arguments.capture(&products, self, graph.ty, value);
        self.argument_values = Some(arguments);
        let value =
            id.ok_or("metadata const parameter value exceeds the supported storage profile")?;
        Ok(ConstArgument::Aggregate {
            ty: graph.ty,
            value,
        })
    }

    pub(in crate::names::types) fn is_ordinal_enum(&self, ty: TypeId, count: usize) -> bool {
        let Shape::Aggregate(_, nominal, ..) = self.types.get(ty) else {
            return false;
        };
        let aggregate = &self.aggregates.nominals[nominal as usize];
        aggregate.is_enum
            && aggregate.variants.len() == count
            && aggregate
                .variants
                .clone()
                .enumerate()
                .all(|(index, variant)| {
                    self.aggregates.variants[variant as usize].fields.is_empty()
                        && self.aggregates.discriminant(variant) == index as u128
                })
    }

    pub(in crate::names::types) fn const_unit_variant(
        &self,
        ty: TypeId,
        ordinal: u32,
    ) -> Option<u32> {
        let Shape::Aggregate(_, nominal, ..) = self.types.get(ty) else {
            return None;
        };
        let nominal = &self.aggregates.nominals[nominal as usize];
        let variant = nominal.variants.start.checked_add(ordinal)?;
        (nominal.is_enum
            && variant < nominal.variants.end
            && self.aggregates.variants[variant as usize].fields.is_empty())
        .then_some(variant)
    }
}

impl ArgumentValues {
    pub(in crate::names::types) fn identity(
        &self,
        typed: &TypedCrate,
        ty: TypeId,
        id: u32,
    ) -> Option<[u64; 2]> {
        self.digest(typed, ty, id, &mut HashMap::default())
    }

    fn digest(
        &self,
        typed: &TypedCrate,
        ty: TypeId,
        id: u32,
        cache: &mut HashMap<(TypeId, u32), [u64; 2]>,
    ) -> Option<[u64; 2]> {
        use std::hash::Hash;
        if let Some(&digest) = cache.get(&(ty, id)) {
            return Some(digest);
        }
        let mut hash = crate::names::types::type_identity::Digest::new();
        let node = &self.nodes[id as usize];
        std::mem::discriminant(node).hash(&mut hash);
        let ordinal = |variant: u32| {
            let owner = typed.aggregates.variants[variant as usize].owner;
            variant - typed.aggregates.nominals[owner as usize].variants.start
        };
        match node {
            Node::Scalar(bits) => bits.hash(&mut hash),
            Node::Variant(variant) => ordinal(*variant).hash(&mut hash),
            Node::Fields(variant, fields) => {
                (variant.map(ordinal), fields.len()).hash(&mut hash);
                for (index, &child) in fields.iter().enumerate() {
                    let child_ty = typed.constant_element_type(ty, *variant, index)?;
                    self.digest(typed, child_ty, child, cache)?.hash(&mut hash);
                }
            }
            Node::Repeat(child, length) => {
                let Shape::Array(element, _) = typed.types.get(ty) else {
                    return None;
                };
                (*length, self.digest(typed, element, *child, cache)?).hash(&mut hash);
            }
            Node::Union {
                variant,
                field,
                value,
            } => {
                let local = *field - typed.aggregates.variants[*variant as usize].fields.start;
                let field_ty = typed.aggregates.field_type(ty, *field);
                (local, self.digest(typed, field_ty, *value, cache)?).hash(&mut hash);
            }
        }
        let digest = hash.words();
        cache.insert((ty, id), digest);
        Some(digest)
    }

    fn intern(&mut self, node: Node) -> Option<u32> {
        let hash = self.hash.hash_one(&node);
        if let Some(&id) = self.ids.find(hash, |&id| self.nodes[id as usize] == node) {
            return Some(id);
        }
        if let Node::Fields(_, fields) = &node {
            self.fields = self.fields.checked_add(fields.len())?;
        }
        if self.fields > 1_048_576 || self.nodes.len() == 1_048_576 {
            return None;
        }
        let id = u32::try_from(self.nodes.len()).ok()?;
        self.nodes.push(node);
        self.ids
            .insert_unique(hash, id, |&id| self.hash.hash_one(&self.nodes[id as usize]));
        Some(id)
    }

    pub(super) fn capture(
        &mut self,
        products: &products::Products,
        typed: &TypedCrate,
        ty: TypeId,
        value: Value,
    ) -> Option<u32> {
        self.capture_value(products, typed, ty, value, 0, &mut HashMap::default())
    }

    fn capture_value(
        &mut self,
        products: &products::Products,
        typed: &TypedCrate,
        ty: TypeId,
        value: Value,
        depth: usize,
        seen: &mut HashMap<(TypeId, u32), u32>,
    ) -> Option<u32> {
        if depth == 128 {
            return None;
        }
        let recurse = |this: &mut Self, child, value, seen: &mut _| {
            this.capture_value(products, typed, child, value, depth + 1, seen)
        };
        match value {
            Value::Scalar(bits) => self.intern(Node::Scalar(bits)),
            Value::Variant(variant) => self.intern(Node::Variant(variant)),
            Value::Product(id) => {
                if let Some(&argument) = seen.get(&(ty, id)) {
                    return Some(argument);
                }
                let (variant, sequence) = products.product(id);
                let shape = typed.types.get(ty);
                let node = match sequence {
                    Sequence::Union(field, value) => Node::Union {
                        variant: variant?,
                        field,
                        value: recurse(self, typed.aggregates.field_type(ty, field), value, seen)?,
                    },
                    Sequence::Repeat(_, 0) => Node::Fields(None, Box::new([])),
                    Sequence::Repeat(value, length) => {
                        let Shape::Array(element, _) = shape else {
                            return None;
                        };
                        Node::Repeat(recurse(self, element, value, seen)?, length)
                    }
                    Sequence::Fields(fields) => {
                        let mut children = Vec::with_capacity(fields.len());
                        for (index, &field) in fields.iter().enumerate() {
                            let child = typed.constant_element_type(ty, variant, index)?;
                            children.push(recurse(self, child, field, seen)?);
                        }
                        if matches!(shape, Shape::Array(..))
                            && let Some(&first) = children.first()
                            && children.iter().all(|&child| first == child)
                        {
                            Node::Repeat(first, children.len() as u64)
                        } else {
                            Node::Fields(variant, children.into_boxed_slice())
                        }
                    }
                };
                let argument = self.intern(node)?;
                seen.insert((ty, id), argument);
                Some(argument)
            }
            _ => None,
        }
    }

    pub(super) fn publish(&self, products: &mut products::Products) -> Vec<Value> {
        let mut values = Vec::with_capacity(self.nodes.len());
        let storage = products.storage(false);
        for node in &self.nodes {
            let value = match node {
                Node::Scalar(bits) => Value::Scalar(*bits),
                Node::Variant(variant) => Value::Variant(*variant),
                Node::Fields(variant, fields) => {
                    storage.pack(*variant, fields.iter().map(|&id| values[id as usize]))
                }
                Node::Repeat(id, length) => storage.repeat(values[*id as usize], *length),
                Node::Union {
                    variant,
                    field,
                    value,
                } => storage.union(*variant, *field, values[*value as usize]),
            };
            values.push(value);
        }
        values
    }

    pub(super) fn load(
        &self,
        products: &mut products::Products,
        cache: &mut HashMap<u32, Value>,
        id: u32,
    ) -> Value {
        if let Some(&value) = cache.get(&id) {
            return value;
        }
        let value = match &self.nodes[id as usize] {
            Node::Scalar(bits) => Value::Scalar(*bits),
            Node::Variant(variant) => Value::Variant(*variant),
            Node::Fields(variant, fields) => {
                let children = fields
                    .iter()
                    .map(|&id| self.load(products, cache, id))
                    .collect::<Vec<_>>();
                products.storage(false).pack(*variant, children.into_iter())
            }
            Node::Repeat(element, length) => {
                let element = self.load(products, cache, *element);
                products.storage(false).repeat(element, *length)
            }
            Node::Union {
                variant,
                field,
                value,
            } => {
                let value = self.load(products, cache, *value);
                products.storage(false).union(*variant, *field, value)
            }
        };
        cache.insert(id, value);
        value
    }
}

impl Evaluation<'_, '_> {
    pub(super) fn argument_value(&mut self, id: u32) -> Option<Value> {
        Some(self.checker.typed.argument_values.as_ref()?.load(
            &mut self.products,
            &mut self.argument_cache,
            id,
        ))
    }

    pub(super) fn intern_argument(
        &mut self,
        source: Site,
        ty: TypeId,
        value: Value,
    ) -> Result<u32> {
        let query::Access::Query(checker) = &mut self.checker else {
            unreachable!()
        };
        let mut args = checker.typed.argument_values.take().unwrap_or_default();
        let id = args.capture(&self.products, &checker.typed, ty, value);
        checker.typed.argument_values = Some(args);
        id.ok_or_else(|| {
            checker.error(
                source,
                "const parameter value exceeds the supported storage profile",
            )
        })
    }
}
