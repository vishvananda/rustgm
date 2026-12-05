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
}
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    ty: TypeId,
    phase: u8,
}
type Placed = Option<[Class; 2]>;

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
        let bytes = query
            .cache
            .nodes
            .get(&ty)
            .ok_or("missing validated C object")?
            .bytes;
        if bytes > 16 {
            return Ok(Classes::Memory);
        }
        Ok(query
            .placed(Key { ty, phase: 0 })?
            .map_or(Classes::Memory, |[first, second]| {
                // A union member can replace the lower half of a vector with
                // an INTEGER class. Its upper half then takes a separate SSE register.
                let second = if second == Class::SseUp && first != Class::Sse {
                    Class::Sse
                } else {
                    second
                };
                Classes::Eightbytes {
                    first,
                    second: (bytes > 8).then_some(second),
                }
            }))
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
