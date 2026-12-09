//! Exceptional cleanup follows shared suffixes of unvisited whole fields.
use crate::{
    sema::{
        compiler_items::{AsyncCleanupPlace, AsyncCleanupPlan, AsyncCleanupRecipe},
        model::Declarations,
    },
    support::{hash::HashMap, retained::Growth},
    types::TypeId,
};

#[derive(Clone, Copy)]
pub(super) struct Field {
    pub(super) parent: Option<usize>,
    pub(super) selection: AsyncCleanupPlace,
    pub(super) ty: TypeId,
}

#[derive(Clone, Copy)]
pub(super) struct Continuation {
    pub(super) field: usize,
    pub(super) next: Option<usize>,
}

#[derive(Clone, Copy)]
pub(super) struct Operation {
    pub(super) field: Option<usize>,
    pub(super) suffix: Option<usize>,
}

pub(super) struct Topology {
    pub(super) fields: Vec<Field>,
    pub(super) suffixes: Vec<Continuation>,
    pub(super) operations: Vec<Operation>,
}

#[derive(Clone, Copy)]
struct Visit {
    ty: TypeId,
    field: Option<usize>,
    following: Option<usize>,
}

impl Topology {
    pub(super) fn build(
        plan: &AsyncCleanupPlan,
        facts: &Declarations,
    ) -> Result<Self, &'static str> {
        let (root, rows) = plan.parts();
        facts.charge_caller_inputs(rows.len(), rows.len().saturating_mul(64))?;
        let mut recipes = HashMap::default();
        recipes.extend(rows.iter().map(|(ty, recipe)| (*ty, recipe)));
        let mut topology = Self {
            fields: Vec::new(),
            suffixes: Vec::new(),
            operations: Vec::new(),
        };
        let mut work = vec![Visit {
            ty: root,
            field: None,
            following: None,
        }];
        while let Some(node) = work.pop() {
            let recipe = recipes
                .get(&node.ty)
                .ok_or("missing checked async cleanup recipe")?;
            match recipe {
                AsyncCleanupRecipe::Empty => {}
                AsyncCleanupRecipe::Synchronous(_) => {
                    topology.operation(facts, node.field, node.following)?;
                }
                AsyncCleanupRecipe::Product { method, fields } => {
                    let within = topology.children(facts, &mut work, node, fields)?;
                    if method.is_some() {
                        // On failure inside a node's custom method, its own
                        // companion is complete, but none of its fields ran.
                        topology.operation(facts, node.field, within)?;
                    }
                }
            }
        }
        Ok(topology)
    }

    fn children(
        &mut self,
        facts: &Declarations,
        work: &mut Vec<Visit>,
        parent: Visit,
        fields: &[(AsyncCleanupPlace, TypeId)],
    ) -> Result<Option<usize>, &'static str> {
        reserve(facts, &mut self.fields, fields.len())?;
        reserve(facts, &mut self.suffixes, fields.len())?;
        reserve(facts, work, fields.len())?;
        let mut following = parent.following;
        for &(selection, ty) in fields.iter().rev() {
            let field = self.fields.len();
            self.fields.push(Field {
                parent: parent.field,
                selection,
                ty,
            });
            work.push(Visit {
                ty,
                field: Some(field),
                following,
            });
            let next = self.suffixes.len();
            self.suffixes.push(Continuation {
                field,
                next: following,
            });
            following = Some(next);
        }
        Ok(following)
    }

    fn operation(
        &mut self,
        facts: &Declarations,
        field: Option<usize>,
        suffix: Option<usize>,
    ) -> Result<(), &'static str> {
        reserve(facts, &mut self.operations, 1)?;
        self.operations.push(Operation { field, suffix });
        Ok(())
    }
}

fn reserve<T>(facts: &Declarations, rows: &mut Vec<T>, count: usize) -> Result<(), &'static str> {
    let growth = Growth::vector::<T>(rows.len(), rows.capacity(), count);
    facts.charge_caller_inputs(growth.work.saturating_add(count), growth.bytes)?;
    rows.try_reserve(count)
        .map_err(|_| "async cleanup traversal allocation failed")
}
