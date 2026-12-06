//! Offset phase preserves mixed nested fields crossing an outer eightbyte boundary.
use super::{Class, EIGHTBYTES, Key, Kind, Node, Placed, Query, REGISTER_BYTES};
struct Child {
    key: Key,
    word: usize,
}
enum Work {
    Enter(Key),
    Finish(Key, Vec<Child>),
}
impl Query<'_> {
    pub(super) fn placed(&mut self, root: Key) -> Result<Placed, &'static str> {
        let mut work = vec![Work::Enter(root)];
        while let Some(next) = work.pop() {
            self.charge(1)?;
            match next {
                Work::Enter(key) => {
                    if self.cache.classes.contains_key(&key) {
                        continue;
                    }
                    let node = self
                        .cache
                        .nodes
                        .get(&key.ty)
                        .ok_or("missing validated C field graph")?;
                    let phase = u64::from(key.offset_mod_64 % 8);
                    if node
                        .bytes
                        .checked_add(phase)
                        .is_none_or(|end| end > REGISTER_BYTES)
                    {
                        return Err("placed C field exceeds the register object span");
                    }
                    if !u32::from(key.offset_mod_64).is_multiple_of(node.align.min(64)) {
                        self.publish(key, None)?;
                    } else if matches!(node.kind, Kind::Vector) {
                        let words = usize::try_from(node.bytes / 8)
                            .map_err(|_| "C class count overflow")?;
                        let mut classes = [Class::None; EIGHTBYTES];
                        classes[0] = Class::Sse;
                        classes[1..words].fill(Class::SseUp);
                        self.publish(key, Some(classes))?;
                    } else if let Kind::Scalar(class) = node.kind {
                        let mut classes = [Class::None; EIGHTBYTES];
                        if node.bytes != 0 {
                            let last = (phase + node.bytes - 1) / 8;
                            for slot in &mut classes
                                [..=usize::try_from(last).map_err(|_| "C class index overflow")?]
                            {
                                *slot = class;
                            }
                        }
                        self.publish(key, Some(classes))?;
                    } else {
                        let children = children(node, key.offset_mod_64)?;
                        self.charge(children.len())?;
                        let keys = children
                            .iter()
                            .rev()
                            .map(|child| Work::Enter(child.key))
                            .collect::<Vec<_>>();
                        work.push(Work::Finish(key, children));
                        work.extend(keys);
                    }
                }
                Work::Finish(key, children) => {
                    let classes = self.merge(children)?;
                    self.publish(key, classes)?;
                }
            }
        }
        self.cache
            .classes
            .get(&root)
            .copied()
            .ok_or("missing C object classes")
    }
    fn merge(&mut self, children: Vec<Child>) -> Result<Placed, &'static str> {
        let mut classes = [Class::None; EIGHTBYTES];
        for child in children {
            self.charge(1)?;
            let Some(summary) = self
                .cache
                .classes
                .get(&child.key)
                .ok_or("missing placed C child classes")?
            else {
                return Ok(None);
            };
            for (index, class) in summary.iter().copied().enumerate() {
                if class == Class::None {
                    continue;
                }
                let slot = classes
                    .get_mut(child.word + index)
                    .ok_or("nested C class exceeds object span")?;
                *slot = match (*slot, class) {
                    (Class::Integer, _) | (_, Class::Integer) => Class::Integer,
                    (Class::Sse, _) | (_, Class::Sse) => Class::Sse,
                    _ => class,
                };
            }
        }
        Ok(Some(classes))
    }
    fn publish(&mut self, key: Key, classes: Placed) -> Result<(), &'static str> {
        self.retain(size_of::<Key>() + size_of::<Placed>() + 48)?;
        self.cache.classes.insert(key, classes);
        Ok(())
    }
}
fn children(node: &Node, offset_mod_64: u8) -> Result<Vec<Child>, &'static str> {
    let mut children = Vec::new();
    let mut push = |ty, offset: u64| -> Result<(), &'static str> {
        let absolute = u64::from(offset_mod_64)
            .checked_add(offset)
            .ok_or("C field placement overflow")?;
        let relative = u64::from(offset_mod_64 % 8) + offset;
        children.push(Child {
            key: Key {
                ty,
                offset_mod_64: u8::try_from(absolute % REGISTER_BYTES)
                    .map_err(|_| "C field phase overflow")?,
            },
            word: usize::try_from(relative / 8).map_err(|_| "C class index overflow")?,
        });
        Ok(())
    };
    match &node.kind {
        Kind::Scalar(_) | Kind::Vector => return Err("scalar C field has no children"),
        Kind::Fields(fields) => {
            for field in fields {
                push(field.ty, field.offset)?;
            }
        }
        Kind::Array {
            element,
            stride,
            length,
        } => {
            if *stride != 0 {
                for index in 0..*length {
                    push(
                        *element,
                        index
                            .checked_mul(*stride)
                            .ok_or("C array placement overflow")?,
                    )?;
                }
            }
        }
    }
    Ok(children)
}
