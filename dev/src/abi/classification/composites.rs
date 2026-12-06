//! Composite validation and placed classes belong to one immutable prepared layout graph.
mod classes;
mod indirect;
mod shapes;
use super::{Class, Classes, Definitions, Layouts, Store, TypeId};
use crate::support::hash::HashMap;
#[derive(Clone, Copy)]
struct Field {
    ty: TypeId,
    offset: u64,
}
enum Kind {
    Scalar(Class),
    Vector,
    Array {
        element: TypeId,
        stride: u64,
        length: u64,
    },
    Fields(Box<[Field]>),
}
struct Node {
    bytes: u64,
    align: u32,
    kind: Kind,
    contains_wide_vector: bool,
}
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    ty: TypeId,
    offset_mod_64: u8,
}
const EIGHTBYTES: usize = 8;
const REGISTER_BYTES: u64 = 64;
type Placed = Option<[Class; EIGHTBYTES]>;

#[derive(Default)]
pub(super) struct Cache {
    nodes: HashMap<TypeId, Node>,
    classes: HashMap<Key, Placed>,
    indirect: HashMap<TypeId, Result<bool, &'static str>>,
}
struct Query<'a> {
    cache: &'a mut Cache,
    types: &'a Store,
    definitions: &'a Definitions,
    layouts: &'a mut Layouts,
    steps: &'a mut usize,
    retained: &'a mut usize,
}
impl Cache {
    #[cfg(test)]
    pub(super) fn counts(&self) -> (usize, usize) {
        (self.nodes.len(), self.classes.len())
    }

    pub(super) fn demand(
        &mut self,
        types: &Store,
        definitions: &Definitions,
        layouts: &mut Layouts,
        ty: TypeId,
        steps: &mut usize,
        retained: &mut usize,
    ) -> Result<Classes, &'static str> {
        let mut query = Query {
            cache: self,
            types,
            definitions,
            layouts,
            steps,
            retained,
        };
        query.validate(ty)?;
        let node = query
            .cache
            .nodes
            .get(&ty)
            .ok_or("missing validated C object")?;
        let (bytes, align) = (node.bytes, node.align);
        if bytes > REGISTER_BYTES || (bytes > 16 && !node.contains_wide_vector) {
            return Ok(Classes::Memory);
        }
        let Some(classes @ [first, second, ..]) = query.placed(Key {
            ty,
            offset_mod_64: 0,
        })?
        else {
            return Ok(Classes::Memory);
        };
        if bytes > 16 {
            let words = usize::try_from(bytes.div_ceil(8)).map_err(|_| "C class count overflow")?;
            if first != Class::Sse || classes[1..words].iter().any(|&class| class != Class::SseUp) {
                return Ok(Classes::Memory);
            }
            return match (bytes, align) {
                (32, 32) => Ok(Classes::Sse256),
                (64, 64) => Ok(Classes::Sse512),
                _ => Err("C wide SIMD boundary requires a naturally aligned full-width object"),
            };
        }
        // An integer union member can replace the lower half of a vector.
        // Its upper half then takes a separate SSE register.
        let second = if second == Class::SseUp && first != Class::Sse {
            Class::Sse
        } else {
            second
        };
        Ok(Classes::Eightbytes {
            first,
            second: (bytes > 8).then_some(second),
        })
    }
}
impl Query<'_> {
    fn charge(&mut self, work: usize) -> Result<(), &'static str> {
        super::account_work(self.steps, work)
    }
    fn retain(&mut self, bytes: usize) -> Result<(), &'static str> {
        super::storage(self.retained, bytes)
    }
}
