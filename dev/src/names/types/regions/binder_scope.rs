use super::{LIMIT, Region, Shape, TypeId, Types};
use crate::fasthash::HashMap;
use crate::names::types::declarations::generics::Argument;
use crate::names::types::store::ObjectBound;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Query {
    ty: TypeId,
    first: u32,
    end: u32,
}

impl Query {
    fn contains(self, region: Region) -> bool {
        matches!(region, Region::Bound { depth, .. } if self.first <= depth && depth < self.end)
    }

    fn nested(self, binders: u32) -> Self {
        Self {
            first: self.first + binders,
            end: self.end + binders,
            ..self
        }
    }
}

enum Task {
    Visit(Query),
    Finish(Query, usize),
}

#[derive(Default)]
pub(super) struct BinderScope {
    answers: HashMap<Query, bool>,
    tasks: Vec<Task>,
    values: Vec<bool>,
}

impl BinderScope {
    pub(super) fn captures(&mut self, types: &Types, ty: TypeId, depth: u32) -> Option<bool> {
        if self.answers.len() >= LIMIT {
            self.answers.clear();
        }
        let cached = self.answers.len();
        let root = Query {
            ty,
            first: 0,
            end: depth,
        };
        self.tasks.push(Task::Visit(root));
        while let Some(task) = self.tasks.pop() {
            match task {
                Task::Visit(query) => {
                    if !types.has_regions(query.ty) {
                        self.values.push(false);
                    } else if let Some(&answer) = self.answers.get(&query) {
                        self.values.push(answer);
                    } else {
                        let start = self.tasks.len();
                        self.tasks.push(Task::Finish(query, self.values.len()));
                        if self.children(types, query) {
                            self.tasks.truncate(start);
                            self.answers.insert(query, true);
                            self.values.push(true);
                        }
                    }
                }
                Task::Finish(query, start) => {
                    let answer = self.values[start..].iter().any(|&child| child);
                    self.values.truncate(start);
                    self.values.push(answer);
                    self.answers.insert(query, answer);
                }
            }
            if self.answers.len() - cached + self.tasks.len() > LIMIT {
                self.tasks.clear();
                self.values.clear();
                return None;
            }
        }
        self.values.pop()
    }

    fn children(&mut self, types: &Types, query: Query) -> bool {
        let mut push = |ty, scope| self.tasks.push(Task::Visit(Query { ty, ..scope }));
        let captured = |regions, scope: Query| {
            types
                .region_lists
                .get(regions)
                .iter()
                .any(|&region| scope.contains(region))
        };
        let arguments = |list| {
            types
                .arguments
                .get(list)
                .iter()
                .filter_map(|&arg| match arg {
                    Argument::Type(ty) => ty.concrete(),
                    Argument::Const(_) => None,
                })
        };
        match types.get(query.ty) {
            Shape::Reference(_, region, referent) => {
                if query.contains(region) {
                    return true;
                }
                push(referent, query);
            }
            Shape::Generator(_, item, inputs) => {
                push(item, query);
                for ty in arguments(inputs) {
                    push(ty, query);
                }
            }
            Shape::Coroutine(_, inputs) => {
                for ty in arguments(inputs) {
                    push(ty, query);
                }
            }
            Shape::Array(ty, _)
            | Shape::DependentArray(ty, _)
            | Shape::Pattern(ty, _)
            | Shape::Slice(ty)
            | Shape::Pointer(_, ty) => push(ty, query),
            Shape::Tuple(elements) => {
                for &ty in types.lists.get(elements) {
                    push(ty, query);
                }
            }
            Shape::Function {
                parameters, result, ..
            } => {
                let scope = query.nested(1);
                push(result, scope);
                for &ty in types.lists.get(parameters) {
                    push(ty, scope);
                }
            }
            Shape::Aggregate(_, _, regions, args)
            | Shape::Opaque(_, _, regions, args)
            | Shape::Future(_, regions, args)
            | Shape::Projection(_, _, regions, args) => {
                let (family_regions, family_args) = types.arguments.family_arguments(args);
                if captured(regions, query) || captured(family_regions, query) {
                    return true;
                }
                for ty in arguments(args).chain(arguments(family_args)) {
                    push(ty, query);
                }
                if let Shape::Projection(_, subject, ..) = types.get(query.ty) {
                    push(subject, query);
                }
            }
            Shape::Closure(_, signature, args, environment) => {
                push(signature, query);
                push(environment, query);
                for ty in arguments(args) {
                    push(ty, query);
                }
            }
            Shape::Item(_, signature, args, regions) => {
                if captured(regions, query) {
                    return true;
                }
                for ty in arguments(args) {
                    push(ty, query);
                }
                push(signature, query);
            }
            Shape::Object(region, bounds) => {
                if query.contains(region) {
                    return true;
                }
                for &bound in types.object_bound_list(bounds) {
                    if let ObjectBound::SelfOutlives(region) = bound
                        && query.contains(region)
                    {
                        return true;
                    }
                    if let Some(inputs) = bound.inputs() {
                        let scope = query.nested(u32::from(inputs.binders != 0));
                        if captured(inputs.lifetimes, scope) {
                            return true;
                        }
                        for ty in arguments(inputs.arguments) {
                            push(ty, scope);
                        }
                        if let Some(result) = bound.result() {
                            push(result, scope);
                        }
                    }
                }
            }
            Shape::Never | Shape::Primitive(_) | Shape::Parameter(..) | Shape::Foreign(_) => {}
        }
        false
    }
}
