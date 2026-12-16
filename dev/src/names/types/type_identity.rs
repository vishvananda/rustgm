use std::hash::{DefaultHasher, Hash, Hasher};

use super::declarations::generics::{Argument, ConstArgument};
use super::store::{List, ObjectBound, ObjectInputs, Region, Shape};
use super::{Checker, Graph, HashMap, Result, Site, TypeId, TypedCrate};

pub(super) mod table;

impl TypedCrate {
    pub(super) fn type_digest(&self, graph: &Graph, ty: TypeId) -> Option<[u64; 2]> {
        let mut digests = self.types.type_digests.borrow_mut();
        Identity {
            graph,
            typed: self,
            digests: digests.get_or_insert_with(Box::default),
        }
        .shape(ty, 0)
    }
}

struct Identity<'a> {
    graph: &'a Graph,
    typed: &'a TypedCrate,
    digests: &'a mut HashMap<TypeId, [u64; 2]>,
}

pub(super) struct Digest([DefaultHasher; 2]);

impl Digest {
    pub(super) fn new() -> Self {
        let mut parts = [DefaultHasher::new(), DefaultHasher::new()];
        parts[0].write_u8(0);
        parts[1].write_u8(1);
        Self(parts)
    }

    pub(super) fn words(self) -> [u64; 2] {
        self.0.map(|part| part.finish())
    }
}

impl Hasher for Digest {
    fn finish(&self) -> u64 {
        self.0[0].finish()
    }

    fn write(&mut self, bytes: &[u8]) {
        for part in &mut self.0 {
            part.write(bytes);
        }
    }
}

impl Identity<'_> {
    fn shape(&mut self, ty: TypeId, depth: usize) -> Option<[u64; 2]> {
        if let Some(&digest) = self.digests.get(&ty) {
            return Some(digest);
        }
        if depth == 128 {
            return None;
        }
        let types = &self.typed.types;
        if let Some(hidden) = types.revealed(ty) {
            return self.shape(hidden, depth + 1);
        }
        let mut hash = Digest::new();
        let shape = types.get(ty);
        std::mem::discriminant(&shape).hash(&mut hash);
        match shape {
            Shape::Never => {}
            Shape::Foreign(def) => self.graph.defining_identity(def).hash(&mut hash),
            Shape::Primitive(kind) => kind.hash(&mut hash),
            Shape::Tuple(fields) => self.types(&mut hash, fields, depth)?,
            Shape::Array(element, length) => {
                length.hash(&mut hash);
                self.shape(element, depth + 1)?.hash(&mut hash);
            }
            Shape::Slice(element) => self.shape(element, depth + 1)?.hash(&mut hash),
            Shape::Pointer(mutable, pointee) => {
                (mutable, self.shape(pointee, depth + 1)?).hash(&mut hash);
            }
            Shape::Reference(mutable, region, pointee) => {
                (mutable, erased(region), self.shape(pointee, depth + 1)?).hash(&mut hash);
            }
            Shape::Function {
                binders,
                parameters,
                result,
                unsafe_,
                abi,
                variadic,
            } => {
                (binders, unsafe_, abi, variadic).hash(&mut hash);
                self.types(&mut hash, parameters, depth)?;
                self.shape(result, depth + 1)?.hash(&mut hash);
            }
            Shape::Aggregate(owner, _, regions, arguments)
            | Shape::Item(owner, _, arguments, regions) => {
                self.graph.defining_identity(owner).hash(&mut hash);
                self.application(&mut hash, regions, arguments, depth)?;
            }
            Shape::Closure(owner, _, arguments, _) => {
                self.graph.defining_identity(owner.symbol()).hash(&mut hash);
                self.application(&mut hash, List::EMPTY, arguments, depth)?;
            }
            Shape::Object(region, bounds) => {
                erased(region).hash(&mut hash);
                self.object(&mut hash, types.object_bound_list(bounds), depth)?;
            }
            Shape::Pattern(base, pattern) => {
                let pattern = match pattern {
                    Some(id) => Some(types.type_patterns.as_ref()?.get(id)),
                    None => None,
                };
                pattern.hash(&mut hash);
                self.shape(base, depth + 1)?.hash(&mut hash);
            }
            Shape::Parameter(..)
            | Shape::DependentArray(..)
            | Shape::Projection(..)
            | Shape::Opaque(..)
            | Shape::Future(..)
            | Shape::Coroutine(..)
            | Shape::Generator(..) => return None,
        }
        let digest = hash.words();
        self.digests.insert(ty, digest);
        Some(digest)
    }

    fn types(&mut self, hash: &mut Digest, list: List, depth: usize) -> Option<()> {
        let types = self.typed.types.lists.get(list);
        types.len().hash(hash);
        for &ty in types {
            self.shape(ty, depth + 1)?.hash(hash);
        }
        Some(())
    }

    fn application(
        &mut self,
        hash: &mut Digest,
        regions: List,
        arguments: List,
        depth: usize,
    ) -> Option<()> {
        let regions = self.typed.types.region_lists.get(regions);
        regions.len().hash(hash);
        for &region in regions {
            erased(region).hash(hash);
        }
        let arguments = self.typed.types.arguments.get(arguments);
        arguments.len().hash(hash);
        for &argument in arguments {
            std::mem::discriminant(&argument).hash(hash);
            match argument {
                Argument::Type(ty) => self.shape(ty.concrete()?, depth + 1)?.hash(hash),
                Argument::Const(argument) => self.constant(hash, argument, depth)?,
            }
        }
        Some(())
    }

    fn constant(&mut self, hash: &mut Digest, value: ConstArgument, depth: usize) -> Option<()> {
        std::mem::discriminant(&value).hash(hash);
        match value {
            ConstArgument::Scalar { ty, bits } => (self.shape(ty, depth + 1)?, bits).hash(hash),
            ConstArgument::Variant { ty, ordinal } => {
                (self.shape(ty, depth + 1)?, ordinal).hash(hash);
            }
            ConstArgument::Aggregate { ty, value } => {
                self.shape(ty, depth + 1)?.hash(hash);
                self.typed
                    .argument_values
                    .as_ref()?
                    .identity(self.typed, ty, value)?
                    .hash(hash);
            }
            ConstArgument::Parameter(_) | ConstArgument::Infer(_) => return None,
        }
        Some(())
    }

    fn object(&mut self, hash: &mut Digest, bounds: &[ObjectBound], depth: usize) -> Option<()> {
        let mut predicates = Vec::with_capacity(bounds.len());
        for &bound in bounds {
            let mut predicate = Digest::new();
            std::mem::discriminant(&bound).hash(&mut predicate);
            let (owner, inputs) = match bound {
                ObjectBound::Principal(owner, inputs) => (owner, Some(inputs)),
                ObjectBound::Marker(owner) => (owner, None),
                ObjectBound::Equality(member, inputs, ty) => {
                    self.shape(ty, depth + 1)?.hash(&mut predicate);
                    (member, Some(inputs))
                }
                ObjectBound::Supertrait(..)
                | ObjectBound::InheritedMarker(_)
                | ObjectBound::SelfOutlives(_) => continue,
            };
            self.graph.defining_identity(owner).hash(&mut predicate);
            if let Some(ObjectInputs {
                binders,
                lifetimes,
                arguments,
            }) = inputs
            {
                binders.hash(&mut predicate);
                self.application(&mut predicate, lifetimes, arguments, depth)?;
            }
            predicates.push(predicate.words());
        }
        predicates.sort_unstable();
        predicates.hash(hash);
        Some(())
    }
}

fn erased(region: Region) -> Region {
    match region {
        Region::Bound { .. } => region,
        _ => Region::Erased,
    }
}
