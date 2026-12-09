//! Flat place construction preserves projections and aggregate evaluation order.
use super::{
    Action, Builder, DefKind, Error, Kind, List, NodeId, Operation, Place, Rvalue, Target, Type,
    TypeId, ValueId, ValueList, Work,
};
use crate::{
    body::ir::{Projection, ProjectionId, ProjectionKind},
    sema::members::{FieldId, Selection},
};

impl Builder<'_> {
    pub(super) fn library_value(
        &mut self,
        node: NodeId,
        value: Option<NodeId>,
    ) -> Result<ValueId, Error> {
        if let Kind::LibraryValue { kind, .. } = self.kind(node) {
            use crate::support::library_types::LibraryValue;
            match kind {
                LibraryValue::FormatOutput { .. } | LibraryValue::FormatSuperLet { .. } => {
                    self.report
                        .formatting_value(crate::resolve::unit::NodeKey {
                            node,
                            ..self.source
                        })?;
                    return self
                        .value(value.ok_or_else(|| {
                            self.error(node, "formatting lost its actual child")
                        })?);
                }
                LibraryValue::FormatConstructor { .. } => {
                    self.report
                        .formatting_value(crate::resolve::unit::NodeKey {
                            node,
                            ..self.source
                        })?;
                    let Some(Type::FunctionItem { item, .. }) =
                        self.facts.types.kind(self.ty(node)?)
                    else {
                        return Err(self.error(node, "formatting lost its actual function item"));
                    };
                    return self.evaluate(
                        node,
                        self.ty(node)?,
                        Rvalue::Function(crate::resolve::model::DefId(item.0)),
                    );
                }
                LibraryValue::FormatInput { .. } => {
                    return Err(self.error(node, "uninstalled formatting input draft"));
                }
                LibraryValue::EnvironmentOption | LibraryValue::FormatLiteral { .. } => {}
            }
        }
        if matches!(
            self.kind(node),
            Kind::LibraryValue {
                kind: crate::support::library_types::LibraryValue::FormatLiteral { .. },
                ..
            }
        ) {
            let value = value
                .ok_or_else(|| self.error(node, "formatting result has no actual string input"))?;
            return self
                .language_call(node, &[value])?
                .ok_or_else(|| self.error(node, "formatting result has no checked source call"));
        }
        let Some(Operation::Construct { variant }) = self.fact(node)?.operation else {
            return Err(self.error(node, "missing library aggregate selection"));
        };
        let start = self.index(node, self.body.arguments.len())?;
        if let Some(value) = value {
            let value = self.value(value)?;
            self.body.arguments.push(value);
        }
        let end = self.index(node, self.body.arguments.len())?;
        let declaration = self.facts.members.variants[variant.0 as usize];
        if end - start != declaration.end - declaration.start {
            return Err(self.error(
                node,
                "library aggregate fields do not match its declaration",
            ));
        }
        self.evaluate(
            node,
            self.ty(node)?,
            Rvalue::Aggregate {
                variant: Some(variant),
                fields: ValueList { start, end },
            },
        )
    }
    pub(super) fn projected_syntax(&self, mut node: NodeId) -> bool {
        if self.has_captured_place(node) {
            return true;
        }
        while let Kind::Group(value) | Kind::Attributed { value, .. } = self.kind(node) {
            node = value;
        }
        matches!(
            self.kind(node),
            Kind::Field { .. }
                | Kind::Index { .. }
                | Kind::Unary {
                    op: crate::syntax::ast::Unary::Dereference,
                    ..
                }
        )
    }
    pub(super) fn pop_place(&mut self, node: NodeId) -> Result<Option<Place>, Error> {
        self.scratch
            .places
            .pop()
            .ok_or_else(|| self.error(node, "place construction stack underflow"))
    }
    pub(super) fn discard_unreachable_place(&mut self, node: NodeId) -> Result<(), Error> {
        if let Kind::InlineAssembly(args) = self.kind(node) {
            let ast = &self.report.package.unit(self.source.file).configured.ast;
            for &arg in ast.list(args).iter().rev() {
                if let Kind::AssemblyOperand {
                    output: Some(place),
                    ..
                } = ast.node(arg).kind
                {
                    self.pop_place(place)?;
                }
            }
            return Ok(());
        }

        if matches!(self.kind(node), Kind::Struct { base: Some(_), .. })
            || matches!(
                self.fact(node)?.operation,
                Some(Operation::AssignPlace { .. } | Operation::Borrow | Operation::Address)
            )
        {
            self.pop_place(node)?;
        }
        Ok(())
    }
    pub(super) fn enter_place(&mut self, node: NodeId, coerce: bool) -> Result<(), Error> {
        if self.current.is_none() {
            self.scratch.places.push(None);
            return Ok(());
        }
        // A comparison borrows the converted value when its operand has a coercion.
        if coerce && self.fact(node)?.adjustment.is_some() {
            self.enter_temporary_place(node);
            return Ok(());
        }
        match self.captured_place(node)? {
            super::environments::Access::Place(place) => {
                self.scratch.places.push(Some(place));
                return Ok(());
            }
            super::environments::Access::Uncaptured => {
                self.scratch.places.push(None);
                return Ok(());
            }
            super::environments::Access::Ordinary => {}
        }
        let transparent: fn(NodeId) -> Work = if coerce {
            Work::CoercedPlace
        } else {
            Work::Place
        };
        match self.kind(node) {
            Kind::Group(value)
            | Kind::Attributed { value, .. }
            | Kind::ConstClosure { closure: value, .. } => {
                self.scratch.work.push(transparent(value));
            }
            Kind::Expansion {
                children,
                tail: Some(value),
            } if children.start == children.end => {
                self.scratch.work.push(transparent(value));
            }
            Kind::Unary {
                op: crate::syntax::ast::Unary::Dereference,
                operand: value,
            }
            | Kind::Field { value, .. } => {
                self.scratch.work.push(Work::FinishPlace(node));
                if matches!(self.fact(node)?.operation, Some(Operation::Call { .. })) {
                    self.scratch.work.push(Work::LanguageReceiver(node));
                }
                let receiver = if matches!(
                    self.fact(node)?.operation,
                    Some(Operation::Field { plan: Some(_), .. })
                ) {
                    self.receiver_place_work(value, node, crate::sema::closures::AccessKind::Field)
                } else {
                    Work::Place(value)
                };
                self.scratch.work.push(receiver);
            }
            Kind::Index { value, index } => {
                self.scratch.work.push(Work::FinishPlace(node));
                self.scratch.work.push(Work::Enter(index));
                if matches!(self.fact(node)?.operation, Some(Operation::Call { .. })) {
                    self.scratch.work.push(Work::LanguageReceiver(node));
                }
                if self.index_operand_plan(node).is_some() {
                    self.scratch.work.push(Work::IndexOperand(node));
                }
                let receiver =
                    self.receiver_place_work(value, node, crate::sema::closures::AccessKind::Index);
                self.scratch.work.push(receiver);
            }
            Kind::Path { .. } | Kind::Name(..)
                if crate::sema::primitive_constants::selected(
                    self.facts,
                    crate::resolve::unit::NodeKey {
                        file: self.source.file,
                        node,
                    },
                )
                .map_err(|e| self.error(node, e))?
                .is_some() =>
            {
                self.enter_temporary_place(node);
            }
            Kind::Path { .. } | Kind::Name(..) => {
                let Some(Target::Definition(definition)) = self.fact(node)?.reference else {
                    return Err(self.error(node, "missing place resolution"));
                };
                let place = match self.report.resolution.definitions[definition.0 as usize].kind {
                    DefKind::Local | DefKind::Parameter => self.local_place(node, definition)?,
                    DefKind::Static => self.static_place(node, definition)?,
                    _ => {
                        self.enter_temporary_place(node);
                        return Ok(());
                    }
                };
                self.scratch.places.push(Some(place));
            }
            _ => {
                self.enter_temporary_place(node);
            }
        }
        Ok(())
    }
    fn enter_temporary_place(&mut self, node: NodeId) {
        self.scratch.work.push(Work::TemporaryPlace(node));
        let work = if self.scratch.unadjusted.last() == Some(&node) {
            Work::EnterUnadjusted(node)
        } else {
            Work::Enter(node)
        };
        self.scratch.work.push(work);
    }
    pub(super) fn project(
        &mut self,
        node: NodeId,
        ty: TypeId,
        base: Place,
        kind: ProjectionKind,
    ) -> Result<Place, Error> {
        let id = self.projection(node, ty, base, kind)?;
        self.statement(node, Action::Project(id))?;
        if self.unwinds() && kind.checks_bounds() {
            self.unwind_after(node)?;
        }
        Ok(Place::Projection(id))
    }
    pub(super) fn projection(
        &mut self,
        node: NodeId,
        ty: TypeId,
        base: Place,
        mut kind: ProjectionKind,
    ) -> Result<ProjectionId, Error> {
        if let ProjectionKind::Field(Selection::Nominal(field)) = kind {
            let union = self
                .facts
                .members
                .variant(field)
                .map(|id| self.facts.members.variants[id.0 as usize].owner)
                .and_then(|owner| self.facts.aggregates.get(owner))
                .is_some_and(|definition| definition.kind == crate::types::aggregate::Kind::Union);
            if union {
                kind = ProjectionKind::UnionField(Selection::Nominal(field));
            }
        }
        let id = ProjectionId(self.index(node, self.body.projections.len())?);
        self.body.projections.push(Projection { base, kind, ty });
        Ok(id)
    }
    pub(super) fn finish_place(&mut self, node: NodeId) -> Result<(), Error> {
        let base = self.pop_place(node)?;
        let place = if let Some(base) = base
            && self.current.is_some()
        {
            if matches!(self.fact(node)?.operation, Some(Operation::Call { .. })) {
                let place = self.language_index_place(node)?;
                self.scratch.places.push(Some(place));
                return Ok(());
            }
            if let Some(Operation::Field {
                plan: Some(plan), ..
            }) = self.fact(node)?.operation
            {
                let place = self.field_call_place(node, base, plan)?;
                self.scratch.places.push(Some(place));
                return Ok(());
            }
            let base = self.automatic_dereferences(node, base)?;
            if self.fact(node)?.operation == Some(Operation::Dereference) {
                let place = self.dereference_place(node, base)?;
                self.scratch.places.push(Some(place));
                return Ok(());
            }
            let kind = match self.fact(node)?.operation {
                Some(Operation::Field { field, plan: None }) => ProjectionKind::Field(field),
                Some(Operation::Index { length }) => {
                    let Kind::Index { index, .. } = self.kind(node) else {
                        return Err(self.error(node, "invalid index selection"));
                    };
                    ProjectionKind::Index {
                        index: self.value(index)?,
                        length,
                    }
                }
                Some(Operation::IndexParameter { length }) => {
                    let Kind::Index { index, .. } = self.kind(node) else {
                        return Err(self.error(node, "invalid symbolic index selection"));
                    };
                    ProjectionKind::IndexParameter {
                        index: self.value(index)?,
                        length,
                    }
                }
                Some(Operation::IndexSubslice(window)) => {
                    let (prefix, suffix) = self
                        .facts
                        .subslice_window(window)
                        .ok_or_else(|| self.error(node, "missing checked array window"))?;
                    ProjectionKind::Subslice { prefix, suffix }
                }
                Some(Operation::IndexSlice) => {
                    let Kind::Index { index, .. } = self.kind(node) else {
                        return Err(self.error(node, "invalid slice index selection"));
                    };
                    ProjectionKind::SliceIndex {
                        index: self.value(index)?,
                    }
                }
                _ => return Err(self.error(node, "missing selected projection")),
            };
            Some(self.project(node, self.ty(node)?, base, kind)?)
        } else {
            None
        };
        self.scratch.places.push(place);
        Ok(())
    }
    pub(super) fn read_place(&mut self, node: NodeId) -> Result<(), Error> {
        if let Some(place) = self.pop_place(node)?
            && self.current.is_some()
        {
            let ty = self.ty(node)?;
            let value = self.evaluate(node, ty, Rvalue::Read(place))?;
            self.save(node, value)?;
            if ty == TypeId::NEVER {
                self.terminate(node, super::Terminator::Unreachable);
            }
        }
        Ok(())
    }
    pub(super) fn aggregate_elements(
        &mut self,
        node: NodeId,
        elements: List,
    ) -> Result<ValueId, Error> {
        let start = self.index(node, self.body.arguments.len())?;
        let unit = self.report.package.unit(self.source.file);
        for element in unit.configured.ast.list(elements) {
            if self.active(*element) {
                self.body.arguments.push(self.value(*element)?);
            }
        }
        let end = self.index(node, self.body.arguments.len())?;
        self.evaluate(
            node,
            self.ty(node)?,
            Rvalue::Aggregate {
                variant: None,
                fields: ValueList { start, end },
            },
        )
    }
    pub(super) fn range_value(
        &mut self,
        node: NodeId,
        start: Option<NodeId>,
        end: Option<NodeId>,
    ) -> Result<ValueId, Error> {
        if let Some((start, end)) = start.zip(end)
            && let Some(value) = self.language_call(node, &[start, end])?
        {
            return Ok(value);
        }
        let Some(Operation::Construct { variant }) = self.fact(node)?.operation else {
            return Err(self.error(node, "missing checked range construction"));
        };
        let start = start.map(|n| self.value(n)).transpose()?;
        let end = end.map(|n| self.value(n)).transpose()?;
        let first = self.index(node, self.body.arguments.len())?;
        let record = self.facts.members.variants[variant.0 as usize];
        for field in &self.facts.members.fields[record.start as usize..record.end as usize] {
            let crate::sema::members::Name::Named(name) = field.name else {
                return Err(self.error(node, "checked range field has no actual name"));
            };
            let value = match self.facts.members.names.get(name) {
                "start" => start,
                "end" | "last" => end,
                _ => None,
            }
            .ok_or_else(|| self.error(node, "checked range field lacks its actual operand"))?;
            self.body.arguments.push(value);
        }
        let last = self.index(node, self.body.arguments.len())?;
        self.evaluate(
            node,
            self.ty(node)?,
            Rvalue::Aggregate {
                variant: Some(variant),
                fields: ValueList {
                    start: first,
                    end: last,
                },
            },
        )
    }
    pub(super) fn repeat(&mut self, node: NodeId, value: NodeId) -> Result<ValueId, Error> {
        let ty = self.ty(node)?;
        let Some(Type::Array { .. } | Type::ArrayTerm { .. }) = self.facts.types.kind(ty) else {
            return Err(self.error(node, "missing repeat array type"));
        };
        self.evaluate(
            node,
            ty,
            Rvalue::Repeat {
                value: self.value(value)?,
                mode: if self.facts.constant_repeats.contains(&super::NodeKey {
                    node,
                    ..self.source
                }) {
                    crate::body::ir::RepeatMode::Constant
                } else {
                    crate::body::ir::RepeatMode::Once
                },
            },
        )
    }
    pub(super) fn construct(
        &mut self,
        node: NodeId,
        fields: List,
        base: Option<NodeId>,
    ) -> Result<ValueId, Error> {
        let Some(Operation::Construct { variant: id }) = self.fact(node)?.operation else {
            return Err(self.error(node, "missing aggregate constructor selection"));
        };
        let variant = self.facts.members.variants[id.0 as usize];
        if self
            .facts
            .aggregates
            .get(variant.owner)
            .is_some_and(|definition| definition.kind == crate::types::aggregate::Kind::Union)
        {
            return self.construct_union(node, fields);
        }
        self.scratch.field_values.clear();
        self.scratch
            .field_values
            .resize((variant.end - variant.start) as usize, None);
        let unit = self.report.package.unit(self.source.file);
        for mut field in unit.configured.ast.list(fields).iter().copied() {
            if !self.active(field) {
                continue;
            }
            while let Kind::Attributed { value, .. } = self.kind(field) {
                field = value;
            }
            let Some(Operation::FieldInit { field: selected }) = self.fact(field)?.operation else {
                return Err(self.error(field, "missing aggregate field selection"));
            };
            self.scratch.field_values[(selected.0 - variant.start) as usize] =
                Some(self.value(field)?);
        }
        if base.is_some() {
            let base = self
                .pop_place(node)?
                .ok_or_else(|| self.error(node, "missing functional update place"))?;
            for index in variant.start..variant.end {
                let ordinal = (index - variant.start) as usize;
                if self.scratch.field_values[ordinal].is_some() {
                    continue;
                }
                let ty = self
                    .facts
                    .update_field(
                        super::NodeKey {
                            node,
                            ..self.source
                        },
                        FieldId(index),
                    )
                    .ok_or_else(|| self.error(node, "missing checked functional update field"))?;
                let place = self.project(
                    node,
                    ty,
                    base,
                    ProjectionKind::Field(Selection::Nominal(FieldId(index))),
                )?;
                self.scratch.field_values[ordinal] =
                    Some(self.evaluate(node, ty, Rvalue::Read(place))?);
            }
        }
        let start = self.index(node, self.body.arguments.len())?;
        for value in &self.scratch.field_values {
            self.body
                .arguments
                .push(value.ok_or_else(|| self.error(node, "missing checked field initializer"))?);
        }
        let end = self.index(node, self.body.arguments.len())?;
        self.evaluate(
            node,
            self.ty(node)?,
            Rvalue::Aggregate {
                variant: Some(id),
                fields: ValueList { start, end },
            },
        )
    }
    fn construct_union(&mut self, node: NodeId, fields: List) -> Result<ValueId, Error> {
        let unit = self.report.package.unit(self.source.file);
        let mut selected = None;
        for mut field in unit.configured.ast.list(fields).iter().copied() {
            if !self.active(field) {
                continue;
            }
            while let Kind::Attributed { value, .. } = self.kind(field) {
                field = value;
            }
            let Some(Operation::FieldInit { field: identity }) = self.fact(field)?.operation else {
                return Err(self.error(field, "missing union initializer selection"));
            };
            if selected.replace((identity, self.value(field)?)).is_some() {
                return Err(self.error(node, "multiple checked union initializers"));
            }
        }
        let (field, value) =
            selected.ok_or_else(|| self.error(node, "missing checked union initializer"))?;
        self.evaluate(
            node,
            self.ty(node)?,
            Rvalue::Union {
                field: Selection::Nominal(field),
                value,
            },
        )
    }
}
