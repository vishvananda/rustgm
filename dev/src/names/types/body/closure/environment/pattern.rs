use super::{
    Access, AccessRoute, AggregateOp, Body, HashMap, Path, PatternId, PatternPaths, Projection,
    Region, Result, Shape, Site, Syntax, View,
};
use crate::names::types::FactResult;
use crate::names::types::patterns::{Capture, Edges, Kind, Member};
use crate::source::Missing;

impl Body<'_, '_> {
    pub(in crate::names::types::body) fn select_capture_pattern(
        &mut self,
        subject: Site,
        pattern: PatternId,
    ) -> Result<()> {
        if self.scratch.capture_uses.is_none() {
            return Ok(());
        }
        let Some(view) = self.capture_view(self.transparent(subject)) else {
            return Ok(());
        };
        if view.exact {
            self.mention_elided_capture_place(subject, view.path)?;
        } else {
            // A computed index must run even when the pattern reads no value.
            let input = self.selected_term_pattern(pattern)?.input;
            self.require_capture(subject, view, input, Access::Read)?;
        }
        if self.capture_selected_pattern(pattern, view)? && view.exact {
            self.capture_uses()
                .pattern_paths
                .get_or_insert_with(Box::default)
                .subjects
                .push((subject, view.path));
        }
        Ok(())
    }

    pub(super) fn mention_elided_capture_place(
        &mut self,
        subject: Site,
        mut path: u32,
    ) -> FactResult<()> {
        if !self
            .checker
            .typed
            .closure_mentions
            .get_or_insert_with(Box::default)
            .elide_place(subject)
        {
            return Ok(());
        }
        let uses = self
            .scratch
            .capture_uses
            .as_mut()
            .ok_or(Missing("capture uses"))?;
        uses.elided_place = true;
        let root = uses.paths[path as usize].root;
        let fields = &mut self.scratch.wildcard_fields;
        fields.clear();
        while let Some((parent, projection)) = uses.paths[path as usize].parent {
            match projection {
                Projection::Field(field) => fields.push(field),
                Projection::Dereference | Projection::OwnedBox => fields.clear(),
            }
            path = parent;
        }
        fields.reverse();
        if self.suspension.block_capture().is_some() {
            self.record_resumable_mention(root)?;
            return Ok(());
        }
        let mut lexical = self
            .closure_lexical
            .as_ref()
            .ok_or(Missing("lexical closure state"))?;
        while !lexical.locals.contains_key(&root) {
            let Some(enclosing) = lexical.enclosing else {
                break;
            };
            lexical = enclosing;
        }
        let mentions = self
            .checker
            .typed
            .closure_mentions
            .as_mut()
            .ok_or(Missing("closure mentions"))?;
        let fields = mentions.insert(lexical.source, root, fields)?;
        mentions.route(
            self.closure_lexical
                .as_ref()
                .ok_or(Missing("lexical closure state"))?,
            lexical.source,
            root,
            fields,
        );
        Ok(())
    }

    // Return whether the pattern actually tests or binds from the subject.
    fn capture_selected_pattern(&mut self, pattern: PatternId, view: View) -> Result<bool> {
        let node = self.selected_term_pattern(pattern)?;
        if matches!(node.kind, Kind::Wildcard)
            && matches!(
                self.checker.syntax(node.source),
                Syntax::Wildcard | Syntax::RestPattern
            )
        {
            return Ok(false);
        }
        if view.exact {
            self.capture_uses()
                .pattern_paths
                .get_or_insert_with(Box::default)
                .nodes
                .push((pattern, view.path));
        }
        match node.kind {
            // Named aggregate constants can still be placeholders here.
            Kind::Wildcard | Kind::Range(_) | Kind::Text(_) => {
                self.require_capture(node.source, view, node.input, Access::Read)?;
                Ok(true)
            }
            Kind::Bind {
                capture,
                subpattern,
                ..
            } => {
                match capture {
                    Capture::Value => {
                        self.require_value_pattern_capture(node.source, view, node.input)?;
                    }
                    Capture::Ref(region, mutable) => {
                        let uses = self.capture_uses();
                        if !uses.moving {
                            uses.borrows
                                .get_or_insert_with(Box::default)
                                .origins
                                .insert(Region::Pending(region), view.path);
                        }
                        let access = if mutable {
                            Access::Mutable
                        } else {
                            Access::Read
                        };
                        self.require_capture(node.source, view, node.input, access)?;
                    }
                }
                if let Some(child) = subpattern {
                    self.capture_selected_pattern(child, view)?;
                }
                Ok(true)
            }
            Kind::Deref { pattern: child, .. } => {
                let mut next = view;
                if view.exact {
                    let Some(Shape::Reference(mutable, region, ty)) = self.shape(node.input).1
                    else {
                        unreachable!();
                    };
                    // A let pattern can shorten the input reference in
                    // the closure's body. The capture borrows the original
                    // shared place, before that local coercion.
                    let origin = if mutable {
                        None
                    } else {
                        let place = self.capture_uses().paths[view.path as usize].ty;
                        match self.shape(place).1 {
                            Some(Shape::Reference(false, origin, _)) => Some(origin),
                            _ => Some(region),
                        }
                    };
                    next.path = self.capture_uses().project(
                        view.path,
                        Projection::Dereference,
                        ty,
                        origin,
                    )?;
                }
                self.capture_selected_pattern(child, next)
            }
            Kind::Product { variant, fields } => {
                let discriminant = variant.is_some_and(|variant| {
                    let aggregates = &self.checker.typed.aggregates;
                    let owner =
                        &aggregates.nominals[aggregates.variants[variant as usize].owner as usize];
                    owner.is_enum && owner.variants.len() > 1
                });
                if discriminant {
                    self.require_capture(node.source, view, node.input, Access::Read)?;
                }
                let boundary = self.capture_field_boundary(node.input);
                Ok(self.capture_pattern_fields(fields, view, boundary)? || discriminant)
            }
            Kind::Slice {
                minimum,
                exact,
                fields,
            } => {
                let length = minimum != 0 || exact;
                if length {
                    self.require_capture(node.source, view, node.input, Access::Read)?;
                }
                Ok(self.capture_pattern_fields(fields, view, false)? || length)
            }
            Kind::Or(alternatives) => {
                let mut reads = false;
                for index in alternatives.indices() {
                    let child = self.checker.typed.patterns.alternatives[index];
                    reads |= self.capture_selected_pattern(child, view)?;
                }
                Ok(reads)
            }
        }
    }

    fn capture_pattern_fields(
        &mut self,
        fields: Edges,
        mut view: View,
        boundary: bool,
    ) -> Result<bool> {
        view.exact &= !boundary;
        let mut reads = false;
        for index in fields.indices() {
            let field = self.checker.typed.patterns.fields[index];
            let mut next = view;
            if view.exact {
                let selection = match field.member {
                    Member::Tuple(index) => Some(AggregateOp::TupleField(index)),
                    Member::Nominal(field) => Some(AggregateOp::Field(field)),
                    _ => None,
                };
                if let Some(selection) = selection {
                    let ty = self.selected_term_pattern(field.pattern)?.input;
                    next.path = self.capture_uses().project(
                        view.path,
                        Projection::Field(selection),
                        ty,
                        None,
                    )?;
                } else {
                    next.exact = false;
                }
            }
            reads |= self.capture_selected_pattern(field.pattern, next)?;
        }
        Ok(reads)
    }

    pub(super) fn finish_pattern_paths(
        pattern_paths: PatternPaths,
        places: &[Path],
        slots: &mut [Option<u32>],
        accesses: &mut HashMap<Site, AccessRoute>,
    ) -> Option<Box<HashMap<PatternId, u32>>> {
        let mut pattern_slots = None;
        for (pattern, path) in pattern_paths.nodes {
            if let Some(slot) = slots[path as usize] {
                pattern_slots
                    .get_or_insert_with(Box::<HashMap<_, _>>::default)
                    .insert(pattern, slot);
            }
        }
        if !pattern_paths.subjects.is_empty() {
            // Exact slots have already been published. Reuse the scratch
            // table to propagate prefixes once, in parent-first order.
            for (index, path) in places.iter().enumerate() {
                if slots[index].is_none()
                    && let Some((parent, _)) = path.parent
                {
                    slots[index] = slots[parent as usize];
                }
            }
            for (subject, path) in pattern_paths.subjects {
                if places[path as usize]
                    .parent
                    .is_some_and(|(parent, _)| slots[parent as usize].is_some())
                {
                    // Lower the original place from its captured ancestor.
                    // Split subjects still use their exact pattern slots.
                    accesses.insert(subject, AccessRoute::PATTERN_SUBJECT);
                }
            }
        }
        pattern_slots
    }
}
