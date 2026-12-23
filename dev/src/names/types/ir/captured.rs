use super::{
    ArenaRange, BlockId, Body, CallOperands, Guard, GuardBody, GuardView, Instruction, Local,
    LocalRole, Model, Range, Rvalue,
};
use super::{BuildResult, append_base};
use crate::names::types::{TypedCrate, store::Shape};
use crate::source::{Missing, output_index};

pub(in crate::names::types) struct CapturedCfg {
    pub(super) model: Box<Model>,
    pub(super) first_scalar: u32,
    pub(super) order: Box<[BlockId]>,
}

impl CapturedCfg {
    pub(super) fn needs_native_unwind(&self, typed: &TypedCrate) -> bool {
        self.model.values.iter().any(|value| match value.kind {
            Rvalue::Call { signature, .. } => {
                matches!(typed.types.get(signature), Shape::Function { abi, .. } if abi.is_ffi_unwind())
            }
            Rvalue::InlineAssembly(template, _) => {
                typed.inline_assembly[template as usize].may_unwind()
            }
            _ => false,
        })
    }
}

pub(super) struct GuardOffsets {
    guards: u32,
    views: u32,
    tests: u32,
    bindings: u32,
    selections: u32,
}

impl GuardOffsets {
    pub(super) fn new(model: &Model, source: &Model) -> BuildResult<Self> {
        Ok(Self {
            guards: append_base(&model.guards, &source.guards)?,
            views: append_base(&model.guard_views, &source.guard_views)?,
            tests: append_base(&model.guard_tests, &source.guard_tests)?,
            bindings: append_base(&model.guard_bindings, &source.guard_bindings)?,
            selections: append_base(&model.selections, &source.selections)?,
        })
    }

    pub(super) fn instruction(&self, instruction: &mut Instruction) {
        match instruction {
            Instruction::GuardStart(id) | Instruction::GuardEnd(id) => *id += self.guards,
            Instruction::GuardUse(id) => *id += self.views,
            _ => {}
        }
    }

    pub(super) fn local(&self, local: &mut Local) {
        if let LocalRole::GuardView(id) = &mut local.role {
            *id += self.views;
        }
    }

    pub(super) fn body(&self, body: &mut GuardBody) -> BuildResult<()> {
        body.guards.shift(self.guards)?;
        body.selections.shift(self.selections)?;
        body.tests.shift(self.tests)?;
        Ok(())
    }

    pub(super) fn guard(&self, guard: &mut Guard) {
        shift(&mut guard.tests, self.tests);
        shift(&mut guard.views, self.views);
        shift(&mut guard.bindings, self.bindings);
    }

    pub(super) fn view(&self, view: &mut GuardView) {
        view.guard += self.guards;
    }

    pub(super) fn alias(&self, id: u32) -> u32 {
        id + self.views
    }
}

impl Model {
    pub(super) fn append_captured(
        &mut self,
        cfg: CapturedCfg,
        first_scalar: u32,
    ) -> BuildResult<Box<[BlockId]>> {
        let mut source = *cfg.model;
        let offsets = GuardOffsets::new(self, &source)?;
        let body = &mut source.bodies[0];
        body.shift_ranges(self)?;
        let statements = append_base(&self.statements, &source.statements)?;
        let values = self.values.len();
        let aggregates = append_base(&self.aggregates, &source.aggregates)?;
        let arguments = append_base(&self.arguments, &source.arguments)?;
        let fields = append_base(&self.fields, &source.fields)?;
        for block in &mut source.blocks {
            shift(&mut block.statements, statements);
        }
        for value in &mut source.values {
            value.kind.shift_indices(
                aggregates,
                arguments,
                &source.large_calls,
                &mut self.large_calls,
            )?;
            if let Rvalue::Scalar(id) = &mut value.kind {
                *id = *id - cfg.first_scalar + first_scalar;
            }
        }
        for aggregate in &mut source.aggregates {
            shift(&mut aggregate.fields, fields);
        }
        if body.guard_index.is_some() {
            for statement in &mut source.statements {
                offsets.instruction(&mut statement.kind);
            }
            for local in &mut source.locals {
                offsets.local(local);
            }
        }
        for guard in &mut source.guard_bodies {
            offsets.body(guard)?;
        }
        for guard in &mut source.guards {
            offsets.guard(guard);
        }
        for view in &mut source.guard_views {
            offsets.view(view);
        }
        self.statement_start = statements as usize;
        self.reference_operation = source.reference_operation;
        self.guard_alias_count += source.guard_alias_count;
        self.bodies.extend(source.bodies);
        self.locals.extend(source.locals);
        self.projections.extend(source.projections);
        self.aggregates.extend(source.aggregates);
        self.fields.extend(source.fields);
        self.values.extend(source.values);
        self.arguments.extend(source.arguments);
        self.statements.extend(source.statements);
        self.blocks.extend(source.blocks);
        self.guard_bodies.extend(source.guard_bodies);
        self.guards.extend(source.guards);
        self.guard_tests.extend(source.guard_tests);
        self.guard_views.extend(source.guard_views);
        self.guard_bindings.extend(source.guard_bindings);
        self.selections.extend(source.selections);
        self.guard_aliases.extend(
            source
                .guard_aliases
                .into_iter()
                .map(|(id, places)| (offsets.alias(id), places)),
        );
        self.promoted_temporaries.extend(
            source
                .promoted_temporaries
                .into_iter()
                .map(|(id, site)| (id + values, site)),
        );
        self.two_phase.extend(
            source
                .two_phase
                .into_iter()
                .map(|(value, call)| (value + values, call)),
        );
        self.guard_decisions = source.guard_decisions;
        self.temporary_ends = source.temporary_ends;
        for end in self.temporary_ends.values_mut() {
            end.statement += statements;
        }
        Ok(cfg.order)
    }
}

impl Body {
    pub(super) fn shift_ranges(&mut self, model: &Model) -> BuildResult<()> {
        self.locals.shift(output_index(model.locals.len())?)?;
        self.projections
            .shift(output_index(model.projections.len())?)?;
        self.values.shift(output_index(model.values.len())?)?;
        self.blocks.shift(output_index(model.blocks.len())?)?;
        if let Some(guard) = self.guard_index {
            self.guard_index = Some(
                guard
                    .checked_add(output_index(model.guard_bodies.len())?)
                    .ok_or(Missing("representable guard body"))?,
            );
        }
        Ok(())
    }
}

impl Rvalue {
    pub(super) fn shift_indices(
        &mut self,
        aggregates: u32,
        arguments: u32,
        source: &[(u32, u32)],
        target: &mut Vec<(u32, u32)>,
    ) -> BuildResult<()> {
        match self {
            Self::Aggregate(id) => *id += aggregates,
            Self::MemoryAssembly(_, first) | Self::InlineAssembly(_, first) => *first += arguments,
            Self::Call { args, .. } => {
                let (first, count) = args.bounds(source);
                *args = CallOperands::new(target, first + arguments, count)?;
            }
            _ => {}
        }
        Ok(())
    }
}

impl ArenaRange {
    fn shift(&mut self, offset: u32) -> BuildResult<()> {
        self.end = self
            .end
            .checked_add(offset)
            .ok_or(Missing("representable body range"))?;
        self.first += offset;
        Ok(())
    }
}

pub(super) fn shift(range: &mut Range<u32>, offset: u32) {
    range.start += offset;
    range.end += offset;
}
