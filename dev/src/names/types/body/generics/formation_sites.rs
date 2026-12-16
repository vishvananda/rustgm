use super::{BlockFlavor, Body, Children, NodeId, Site, Span, Syntax, UnaryOp};
use crate::syntax::TypeFlavor;

#[derive(Clone, Copy, Default)]
pub(in crate::names::types::body) struct NominalFormationSites {
    // Both origins are in the file of the constructor path used as the key.
    pub(in crate::names::types::body) expression: Option<NodeId>,
    pub(super) binding: Option<NodeId>,
}

#[derive(Clone, Copy)]
struct ValueUse {
    binding: Site,
    annotation: Option<(Site, bool)>,
    aggregate_element: bool,
    invoked: bool,
}

impl Body<'_, '_> {
    pub(in crate::names::types::body) fn retain_constructor_binding(
        &mut self,
        initializer: Site,
        pattern: Site,
        annotation: Option<(Site, bool)>,
    ) {
        let pattern = self.transparent(pattern);
        let binding = match self.checker.syntax(pattern) {
            Syntax::Binding { .. } | Syntax::Wildcard => pattern,
            _ => self.reborrow_source(initializer),
        };
        let mut context = ValueUse {
            binding,
            annotation,
            aggregate_element: false,
            invoked: false,
        };
        let mut pending = Vec::new();
        let mut source = initializer;
        loop {
            source = self.transparent(source);
            if let Some(values) = self
                .scratch
                .nominal_break_values
                .as_ref()
                .and_then(|values| values.get(&source))
            {
                pending.extend(values.iter().map(|&value| (value, context)));
            }
            match self.checker.syntax(source) {
                Syntax::Block(BlockFlavor::Plain | BlockFlavor::Unsafe, _, Some(inner))
                | Syntax::Unary(UnaryOp::Borrow | UnaryOp::BorrowMut, inner)
                | Syntax::Label(_, inner)
                    if self.checker.active(source.child(inner)) =>
                {
                    source = source.child(inner);
                    continue;
                }
                Syntax::Call(callee, _) => {
                    // Only the callee can construct the result here. A
                    // constructor in an argument retains its own use site.
                    context.invoked = true;
                    source = source.child(callee);
                    continue;
                }
                Syntax::Cast(inner, _) => {
                    context.aggregate_element = false;
                    source = source.child(inner);
                    continue;
                }
                Syntax::If(_, then, Some(otherwise)) => {
                    context.aggregate_element = false;
                    pending.push((source.child(otherwise), context));
                    source = source.child(then);
                    continue;
                }
                Syntax::Match(_, arms) => {
                    context.aggregate_element = false;
                    pending.extend(
                        self.checker
                            .children(source, arms)
                            .rev()
                            .filter_map(|arm| self.checker.graph.unwrapped(arm))
                            .filter_map(|arm| match self.checker.syntax(arm) {
                                Syntax::Arm(_, _, value) => Some((arm.child(value), context)),
                                _ => None,
                            }),
                    );
                }
                Syntax::Tuple(children) | Syntax::Array(children) => {
                    self.queue_aggregate_formation(source, children, context, &mut pending);
                }
                Syntax::Repeat(value, _) => {
                    context.aggregate_element = true;
                    source = source.child(value);
                    continue;
                }
                Syntax::Field(base, name) => {
                    if let Some(field) = self.formation_tuple_field(source.child(base), name) {
                        source = field;
                        continue;
                    }
                }
                Syntax::Struct(path, ..) => {
                    self.record_formation_binding(source.child(path), context);
                }
                Syntax::Name | Syntax::Path(..)
                    if (!context.aggregate_element
                        || context.invoked
                        || context.annotation.is_some())
                        && self.checker.references.get(&source).is_some_and(|def| {
                            self.checker.typed.aggregates.constructors.contains_key(def)
                        }) =>
                {
                    self.record_formation_binding(source, context);
                }
                _ => {}
            }
            let Some((next, use_)) = pending.pop() else {
                break;
            };
            source = next;
            context = use_;
        }
    }

    fn queue_aggregate_formation(
        &self,
        source: Site,
        children: Children,
        context: ValueUse,
        pending: &mut Vec<(Site, ValueUse)>,
    ) {
        let annotations = context.annotation.and_then(|(site, known)| {
            let Syntax::Type(TypeFlavor::Tuple, children) = self.checker.syntax(site) else {
                return None;
            };
            Some((site, children, known))
        });
        let mut types =
            annotations.map(|(site, children, _)| self.checker.children(site, children));
        let start = pending.len();
        for child in self
            .checker
            .children(source, children)
            .filter(|&child| self.checker.active(child))
        {
            let annotation = types
                .as_mut()
                .and_then(Iterator::next)
                .zip(annotations.map(|(_, _, known)| known));
            pending.push((
                child,
                ValueUse {
                    annotation,
                    aggregate_element: true,
                    ..context
                },
            ));
        }
        pending[start..].reverse();
    }

    fn formation_tuple_field(&self, base: Site, name: Span) -> Option<Site> {
        let base = self.reborrow_source(base);
        let Syntax::Tuple(children) = self.checker.syntax(base) else {
            return None;
        };
        let index = self
            .checker
            .graph
            .modules
            .file(base.file)
            .source
            .spelling(name)
            .parse::<usize>()
            .ok()?;
        self.checker
            .children(base, children)
            .filter(|&child| self.checker.active(child))
            .nth(index)
    }

    fn record_formation_binding(&mut self, path: Site, context: ValueUse) {
        // A concrete written pointer type is already a use. With a hole,
        // inference first forms the written result as a nominal application.
        let binding = match context.annotation {
            Some((site, known)) => match self.checker.syntax(site) {
                Syntax::FunctionType(id) if !known && !context.invoked => {
                    let file = self.checker.graph.modules.file(site.file);
                    let result = file.arena.items.function_types[id as usize].result;
                    result.map_or(site, |result| site.child(result))
                }
                Syntax::InferType | Syntax::Name | Syntax::Path(..) | Syntax::FunctionType(_) => {
                    site
                }
                _ => return,
            },
            None => context.binding,
        };
        debug_assert_eq!(path.file, binding.file);
        self.scratch
            .nominal_formation_sites
            .entry(path)
            .or_default()
            .binding = Some(binding.node);
    }
}
