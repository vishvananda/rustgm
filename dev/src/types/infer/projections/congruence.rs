//! Applications of one associated item to identical inputs are one type.
use super::{Constructor, Context, Error, Store, TermId, Value};
use crate::types::infer::arguments::Slot;

impl Context {
    /// Whether two roots apply one associated item to identical inputs. Equal
    /// inputs give equal results whether or not either side is normal, so this
    /// infers nothing: inputs compare by root, by settled identity or again as
    /// applications, and any other difference is not congruence. Lifetime
    /// inputs must be identical too: result equality implies no region
    /// equation, and a rigid alias relates its lifetimes through its complete
    /// normal form instead.
    pub(in crate::types::infer) fn congruent_applications(
        &mut self,
        store: &Store,
        roots: (TermId, TermId),
    ) -> Result<bool, Error> {
        let mut work = vec![roots];
        while let Some((left, right)) = work.pop() {
            self.step()?;
            let (left, right) = (self.root(left)?, self.root(right)?);
            if left == right {
                continue;
            }
            match (self.settled_type(left), self.settled_type(right)) {
                (Some(a), Some(b)) if a == b => continue,
                (Some(_), Some(_)) => return Ok(false),
                _ => {}
            }
            let values = (
                self.terms[left.0 as usize].value,
                self.terms[right.0 as usize].value,
            );
            match values {
                (Value::Known(a), Value::Known(b)) if a == b => continue,
                (Value::Variable(_), _) | (_, Value::Variable(_)) => return Ok(false),
                _ => {}
            }
            let (Constructor::Projection(a), Constructor::Projection(b)) = (
                self.materialize(store, left)?,
                self.materialize(store, right)?,
            ) else {
                return Ok(false);
            };
            if a.item != b.item || a.trait_arguments != b.trait_arguments {
                return Ok(false);
            }
            let count = self.slots(a.arguments)?.len();
            if count != self.slots(b.arguments)?.len() {
                return Ok(false);
            }
            self.account_work(count)?;
            for index in 0..count {
                match (
                    self.slots(a.arguments)?[index],
                    self.slots(b.arguments)?[index],
                ) {
                    (Slot::Lifetime(a), Slot::Lifetime(b)) if a == b => {}
                    (Slot::Type, Slot::Type) => {}
                    (Slot::Const(a), Slot::Const(b)) if a == b => {}
                    _ => return Ok(false),
                }
            }
            let (first, second) = (self.terms[left.0 as usize], self.terms[right.0 as usize]);
            let width = first.end - first.start;
            if width != second.end - second.start {
                return Ok(false);
            }
            self.account_work(width as usize)?;
            for offset in 0..width {
                work.push((
                    self.edges[(first.start + offset) as usize],
                    self.edges[(second.start + offset) as usize],
                ));
            }
        }
        Ok(true)
    }
}
