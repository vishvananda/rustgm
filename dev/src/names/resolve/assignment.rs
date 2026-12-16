use std::fmt::Write;

use super::{
    Children, Error, NodeId, Resolver, Result, Role, ScopeId, Site, Syntax, UnaryOp, Work,
};
use crate::source::Span;
use crate::syntax::{BinaryOperator, BlockFlavor, PatternFlavor};

impl Resolver {
    pub(super) fn lower_destructuring_assignment(
        &mut self,
        site: Site,
        scope: ScopeId,
        op: BinaryOperator,
        left: NodeId,
        right: NodeId,
    ) -> Result<bool> {
        let file = &mut self.graph.modules.files[site.file.index()];
        let left = assignee(file, left);
        if !matches!(
            file.arena.node(left).kind,
            Syntax::Tuple(_)
                | Syntax::Array(_)
                | Syntax::Struct(..)
                | Syntax::Call(..)
                | Syntax::Wildcard
        ) {
            return Ok(false);
        }
        let original = file.span(site.node);
        let start = file.source.len();
        let mut lower = Assignment {
            file,
            site,
            op,
            fields: Vec::new(),
            statements: vec![left],
            name: String::new(),
        };
        let pattern = lower.pattern(left, false, 0)?;
        let arena = &mut lower.file.arena;
        let binding = arena.push(
            original,
            Syntax::Let {
                super_let: false,
                pattern,
                ty: None,
                value: Some(right),
                otherwise: None,
            },
        );
        lower.statements[0] = binding;
        let statements = arena.list(&lower.statements);
        let block = arena.push(
            original,
            Syntax::Block(BlockFlavor::Plain, statements, None),
        );
        arena.replace(site.node, block);
        lower.file.intern_generated(&mut self.graph.names);
        let expansion = self
            .graph
            .expansion
            .as_mut()
            .ok_or(crate::source::Missing("assignment expansion state"))?;
        if lower.file.source.len() != start {
            let span = Span {
                start,
                end: lower.file.source.len(),
            };
            expansion.record_desugared_source(site.file, span, original);
        }
        expansion
            .assignment_patterns
            .get_or_insert_with(Box::default)
            .insert(Site {
                file: site.file,
                node: pattern,
            });
        self.work.push(Work::Node(site, scope, Role::Value));
        Ok(true)
    }
}

struct Assignment<'a> {
    file: &'a mut super::super::load::File,
    site: Site,
    op: BinaryOperator,
    fields: Vec<NodeId>,
    statements: Vec<NodeId>,
    name: String,
}

impl Assignment<'_> {
    fn pattern(&mut self, node: NodeId, allow_rest: bool, depth: u32) -> Result<NodeId> {
        let node = assignee(self.file, node);
        let span = self.file.span(node);
        if depth == 128 {
            return Err(Error::new(
                self.site.file,
                span.start,
                "assignment pattern nesting limit exceeded",
            ));
        }
        let syntax = match self.file.arena.node(node).kind {
            Syntax::Wildcard => return Ok(node),
            Syntax::Range(false, None, None) if allow_rest => Syntax::RestPattern,
            Syntax::Tuple(items) => Syntax::Pattern(
                PatternFlavor::Tuple,
                None,
                self.patterns(items, false, depth)?,
            ),
            Syntax::Array(items) => Syntax::Pattern(
                PatternFlavor::Slice,
                None,
                self.patterns(items, false, depth)?,
            ),
            Syntax::Call(path, items) if self.is_constructor_path(path) => Syntax::Pattern(
                PatternFlavor::Variant,
                Some(path),
                self.patterns(items, false, depth)?,
            ),
            Syntax::Struct(path, fields, base)
                if base.is_none_or(|base| {
                    matches!(self.file.arena.node(base).kind, Syntax::RestPattern)
                }) =>
            {
                Syntax::StructPattern(path, self.patterns(fields, true, depth)?, base.is_some())
            }
            Syntax::Name
            | Syntax::Path(..)
            | Syntax::Qualified(..)
            | Syntax::Field(..)
            | Syntax::Index(..)
            | Syntax::Unary(UnaryOp::Deref, _) => return self.capture(node, span),
            _ => {
                return Err(Error::new(
                    self.site.file,
                    span.start,
                    "assignment requires a place",
                ));
            }
        };
        Ok(self.file.arena.push(span, syntax))
    }

    fn patterns(&mut self, items: Children, named: bool, depth: u32) -> Result<Children> {
        let mark = self.fields.len();
        let mut index = 0;
        let mut rest = false;
        while let Some(item) = self.file.arena.child_at(items, index) {
            index += 1;
            let Some(item) = self.file.unwrap(item) else {
                continue;
            };
            let pattern = if named {
                let Syntax::FieldInit(name, value) = self.file.arena.node(item).kind else {
                    unreachable!()
                };
                let value = self.pattern(value, false, depth + 1)?;
                self.file
                    .arena
                    .push(self.file.span(item), Syntax::PatternField(name, value))
            } else {
                let item = assignee(self.file, item);
                if matches!(
                    self.file.arena.node(item).kind,
                    Syntax::Range(false, None, None)
                ) && std::mem::replace(&mut rest, true)
                {
                    return Err(Error::new(
                        self.site.file,
                        self.file.span(item).start,
                        "multiple rest patterns in one assignment pattern",
                    ));
                }
                self.pattern(item, true, depth + 1)?
            };
            self.fields.push(pattern);
        }
        let list = self.file.arena.list(&self.fields[mark..]);
        self.fields.truncate(mark);
        Ok(list)
    }

    fn is_constructor_path(&self, path: NodeId) -> bool {
        matches!(
            self.file.arena.node(path).kind,
            Syntax::Name | Syntax::Path(..) | Syntax::Applied(..)
        )
    }

    fn capture(&mut self, target: NodeId, span: Span) -> Result<NodeId> {
        // These local names cannot occur in Rust source. Each assignment
        // has its own block, so the same names can be interned across uses.
        self.name.clear();
        let index = self
            .statements
            .len()
            .checked_sub(1)
            .ok_or(crate::source::Missing("assignment statement"))?;
        write!(self.name, "$assign{index}")
            .map_err(|_| crate::source::Missing("formatted assignment name"))?;
        let name = self
            .file
            .source
            .append(&self.name)
            .map_err(|error| Error::new(self.site.file, span.start, error.message))?;
        let arena = &mut self.file.arena;
        let value = arena.push(name, Syntax::Name);
        let write = arena.push(span, Syntax::Binary(self.op, target, value));
        self.statements
            .push(arena.push(span, Syntax::Statement(write, true)));
        Ok(arena.push(
            span,
            Syntax::Binding {
                mutable: false,
                by_ref: false,
                name,
                subpattern: None,
            },
        ))
    }
}

fn assignee(file: &super::super::load::File, mut node: NodeId) -> NodeId {
    loop {
        node = match file.arena.node(node).kind {
            Syntax::Group(inner) | Syntax::Attributed(_, _, inner) => inner,
            Syntax::Expansion(items, Some(inner)) if file.arena.children(items).len() == 0 => inner,
            _ => return node,
        };
    }
}
