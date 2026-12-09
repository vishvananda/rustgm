//! Exceptional cleanup follows shared suffixes of unvisited whole fields.
use crate::{
    sema::{
        compiler_items::{AsyncCleanupPlace, AsyncCleanupPlan, AsyncCleanupRecipe},
        members::VariantId,
        model::Declarations,
    },
    support::{hash::HashMap, retained::Growth},
    types::{TypeId, instance::Instance},
};

#[derive(Clone, Copy)]
pub(super) struct Field {
    pub(super) parent: Option<usize>,
    pub(super) selection: AsyncCleanupPlace,
    pub(super) ty: TypeId,
}

#[derive(Clone, Copy)]
pub(super) struct Continuation {
    pub(super) cleanup: Cleanup,
    pub(super) next: Option<usize>,
}

#[derive(Clone, Copy)]
pub(super) enum Cleanup {
    WholeField(usize),
    ReleaseBox {
        field: Option<usize>,
        method: Instance,
    },
    SelectVariant {
        field: Option<usize>,
        variant: VariantId,
        chosen: Option<usize>,
    },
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

enum Work {
    Body(Visit),
    ReleaseBox(Operation),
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
        let mut work = vec![Work::Body(Visit {
            ty: root,
            field: None,
            following: None,
        })];
        while let Some(item) = work.pop() {
            let node = match item {
                Work::Body(node) => node,
                Work::ReleaseBox(step) => {
                    topology.operation(facts, step.field, step.suffix)?;
                    continue;
                }
            };
            let recipe = recipes
                .get(&node.ty)
                .ok_or("missing checked async cleanup recipe")?;
            match recipe {
                AsyncCleanupRecipe::Empty => {}
                AsyncCleanupRecipe::Synchronous(_) => {
                    topology.operation(facts, node.field, node.following)?;
                }
                AsyncCleanupRecipe::Product {
                    method,
                    release_box,
                    fields,
                } => {
                    let within = if let Some(release) = *release_box {
                        topology.box_children(facts, &mut work, node, fields, release)?
                    } else {
                        topology.children(facts, &mut work, node, fields)?
                    };
                    if method.is_some() {
                        // On failure inside a node's custom method, its own
                        // companion is complete, but none of its fields ran.
                        topology.operation(facts, node.field, within)?;
                    }
                }
                AsyncCleanupRecipe::Variants { method, cases } => {
                    let mut otherwise = None;
                    for case in cases.iter().rev() {
                        let chosen = topology.children(facts, &mut work, node, &case.fields)?;
                        if method.is_some() {
                            let test = topology.suffixes.len();
                            reserve(facts, &mut topology.suffixes, 1)?;
                            topology.suffixes.push(Continuation {
                                cleanup: Cleanup::SelectVariant {
                                    field: node.field,
                                    variant: case.variant,
                                    chosen,
                                },
                                next: otherwise,
                            });
                            otherwise = Some(test);
                        }
                    }
                    if method.is_some() {
                        topology.operation(facts, node.field, otherwise.or(node.following))?;
                    }
                }
            }
        }
        Ok(topology)
    }

    /// Both edges of an exceptional variant test can reach a continuation.
    pub(super) fn active_suffixes(&self) -> Vec<bool> {
        let mut active = vec![false; self.suffixes.len()];
        let mut work = Vec::new();
        for op in &self.operations {
            work.extend(op.suffix);
            while let Some(id) = work.pop() {
                if std::mem::replace(&mut active[id], true) {
                    continue;
                }
                let suffix = self.suffixes[id];
                work.extend(suffix.next);
                if let Cleanup::SelectVariant { chosen, .. } = suffix.cleanup {
                    work.extend(chosen);
                }
            }
        }
        active
    }

    fn box_children(
        &mut self,
        facts: &Declarations,
        work: &mut Vec<Work>,
        node: Visit,
        fields: &[(AsyncCleanupPlace, TypeId)],
        method: Instance,
    ) -> Result<Option<usize>, &'static str> {
        let content = usize::from(
            fields
                .first()
                .is_some_and(|(place, _)| matches!(place, AsyncCleanupPlace::BoxContent)),
        );
        let (pointee, shell) = fields.split_at(content);
        let after_release = self.children(facts, work, node, shell)?;
        reserve(facts, &mut self.suffixes, 1)?;
        let release = self.suffixes.len();
        self.suffixes.push(Continuation {
            cleanup: Cleanup::ReleaseBox {
                field: node.field,
                method,
            },
            next: after_release,
        });
        reserve(facts, work, 1)?;
        work.push(Work::ReleaseBox(Operation {
            field: node.field,
            suffix: after_release,
        }));
        self.children(
            facts,
            work,
            Visit {
                following: Some(release),
                ..node
            },
            pointee,
        )
    }

    fn children(
        &mut self,
        facts: &Declarations,
        work: &mut Vec<Work>,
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
            work.push(Work::Body(Visit {
                ty,
                field: Some(field),
                following,
            }));
            let next = self.suffixes.len();
            self.suffixes.push(Continuation {
                cleanup: Cleanup::WholeField(field),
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
