use super::{
    Body, Decode, Encode, Guard, GuardBody, GuardView, Instruction, LocalId, LocalRole, Model,
    NonZeroU32, ProjectionId, Shape, WireResult, body_range,
};
use crate::names::metadata::wire_index;
use crate::names::types::ir::BuildResult;
use crate::names::types::ir::captured::GuardOffsets;

pub(super) struct TemplateGuards<'a> {
    model: &'a Model,
    facts: &'a GuardBody,
    guards: &'a [Guard],
    first_view: u32,
    first_binding: u32,
}

impl<'a> TemplateGuards<'a> {
    pub(super) fn new(model: &'a Model, body: &Body) -> WireResult<Option<Self>> {
        let Some(facts) = model.guard_body(body) else {
            return Ok(None);
        };
        let guards = &model.guards[facts.guards.indices()];
        let first_view = guards
            .first()
            .map_or(wire_index(model.guard_views.len())?, |guard| {
                guard.views.start
            });
        let first_binding = guards
            .first()
            .map_or(wire_index(model.guard_bindings.len())?, |guard| {
                guard.bindings.start
            });
        Ok(Some(Self {
            model,
            facts,
            guards,
            first_view,
            first_binding,
        }))
    }

    pub(super) fn indices(&self) -> [u32; 2] {
        [self.facts.guards.first, self.first_view]
    }

    pub(super) fn write(self, wire: &mut Encode<'_>) -> WireResult<()> {
        let tests = &self.model.guard_tests[self.facts.tests.indices()];
        let views_end = self
            .guards
            .last()
            .map_or(self.first_view, |guard| guard.views.end);
        let views = &self.model.guard_views[self.first_view as usize..views_end as usize];
        let bindings_end = self
            .guards
            .last()
            .map_or(self.first_binding, |guard| guard.bindings.end);
        let bindings =
            &self.model.guard_bindings[self.first_binding as usize..bindings_end as usize];
        let selections = &self.model.selections[self.facts.selections.indices()];
        for count in [
            self.guards.len(),
            tests.len(),
            views.len(),
            bindings.len(),
            selections.len(),
        ] {
            wire.row.count(count)?;
        }
        for guard in self.guards {
            for (range, base) in [
                (&guard.tests, self.facts.tests.first),
                (&guard.views, self.first_view),
                (&guard.bindings, self.first_binding),
            ] {
                wire.row.word(range.start - base);
                wire.row.word(range.end - base);
            }
        }
        for &test in tests {
            wire.place(test)?;
        }
        for (index, view) in views.iter().enumerate() {
            wire.row.word(view.guard - self.facts.guards.first);
            wire.row.count(view.local.index())?;
            wire.row.byte(view.by_ref.into());
            let id = self.first_view + wire_index(index)?;
            let origins = if view.multiple {
                &self.model.guard_aliases[&id]
            } else {
                view.origin.as_slice()
            };
            wire.row.count(origins.len())?;
            for &origin in origins {
                wire.place(origin)?;
            }
        }
        for &binding in bindings {
            wire.place(binding)?;
        }
        for &selection in selections {
            wire.row.count(selection.index())?;
        }
        Ok(())
    }
}

impl Decode<'_, '_, '_> {
    pub(super) fn guard_index(&mut self, arena: usize) -> WireResult<u32> {
        let id = self.input.row.word()?;
        let limit = id
            .checked_add(1)
            .ok_or("metadata guard index out of bounds")? as usize;
        self.guard_references[arena] = self.guard_references[arena].max(limit);
        Ok(id)
    }

    pub(super) fn guards(&mut self, model: &mut Model) -> WireResult<NonZeroU32> {
        let guards = self.input.row.count(24)?;
        let tests = self.input.row.count(5)?;
        let views = self.input.row.count(13)?;
        let bindings = self.input.row.count(5)?;
        let selections = self.input.row.count(4)?;
        let [guard_uses, view_uses, selection_uses] = self.guard_references;
        if guards == 0 && selections == 0
            || guard_uses > guards
            || view_uses > views
            || selection_uses > selections
        {
            return Err("invalid metadata guard tables");
        }
        let mut views_end = 0;
        let mut bindings_end = 0;
        for _ in 0..guards {
            let guard = Guard {
                tests: self.range(tests)?,
                views: self.range(views)?,
                bindings: self.range(bindings)?,
            };
            if guard.views.start != views_end || guard.bindings.start != bindings_end {
                return Err("invalid metadata guard ranges");
            }
            views_end = guard.views.end;
            bindings_end = guard.bindings.end;
            model.guards.push(guard);
        }
        if views_end as usize != views || bindings_end as usize != bindings {
            return Err("invalid metadata guard ranges");
        }
        let projections = self.bounds.projections;
        for _ in 0..tests {
            model.guard_tests.push(self.place(projections)?);
        }
        for index in 0..views {
            self.guard_view(model, index)?;
        }
        for _ in 0..bindings {
            model.guard_bindings.push(self.place(projections)?);
        }
        for _ in 0..selections {
            let index = self.index(projections)?;
            model.selections.push(ProjectionId::new(index));
        }
        let is_view =
            |local: LocalId| matches!(model.locals[local.index()].role, LocalRole::GuardView(_));
        if model.locals.iter().enumerate().any(|(index, local)| {
            matches!(local.role, LocalRole::GuardView(view) if model.guard_views[view as usize].local.index() != index)
        }) || model.statements.iter().any(|statement| {
            matches!(statement.kind, Instruction::BindView(local, _) if !is_view(local))
        }) {
            return Err("invalid metadata guard binding");
        }
        model.guard_bodies.push(GuardBody {
            guards: body_range(guards)?,
            selections: body_range(selections)?,
            tests: body_range(tests)?,
        });
        Ok(NonZeroU32::MIN)
    }

    fn guard_view(&mut self, model: &mut Model, index: usize) -> WireResult<()> {
        let guard = wire_index(self.index(model.guards.len())?)?;
        let local = self.local_id()?;
        let by_ref = self.input.row.boolean()?;
        let count = self.input.row.count(5)?;
        let id = wire_index(index)?;
        if !model.guards[guard as usize].views.contains(&id)
            || !matches!(model.locals[local.index()].role, LocalRole::GuardView(view) if view == id)
            || by_ref
                && (count != 0
                    || !matches!(
                        self.typed.types.get(model.locals[local.index()].ty),
                        Shape::Reference(..)
                    ))
        {
            return Err("invalid metadata guard view");
        }
        let mut origin = None;
        if count == 1 {
            origin = Some(self.place(self.bounds.projections)?);
        } else if count > 1 {
            let mut aliases = Vec::with_capacity(count);
            for _ in 0..count {
                aliases.push(self.place(self.bounds.projections)?);
            }
            model.guard_alias_count += count;
            model.guard_aliases.insert(id, aliases);
        }
        model.guard_views.push(GuardView {
            guard,
            local,
            origin,
            multiple: count > 1,
            by_ref,
        });
        Ok(())
    }
}

impl Model {
    pub(super) fn append_imported_guards(
        &mut self,
        source: &Self,
        locals: usize,
    ) -> BuildResult<()> {
        let offsets = GuardOffsets::new(self, source)?;
        for local in &mut self.locals[locals..] {
            offsets.local(local);
        }
        self.statements
            .extend(source.statements.iter().copied().map(|mut statement| {
                offsets.instruction(&mut statement.kind);
                statement
            }));
        for mut body in source.guard_bodies.iter().cloned() {
            offsets.body(&mut body)?;
            self.guard_bodies.push(body);
        }
        self.guards
            .extend(source.guards.iter().cloned().map(|mut guard| {
                offsets.guard(&mut guard);
                guard
            }));
        self.guard_views
            .extend(source.guard_views.iter().cloned().map(|mut view| {
                offsets.view(&mut view);
                view
            }));
        self.guard_aliases.extend(
            source
                .guard_aliases
                .iter()
                .map(|(&id, origins)| (offsets.alias(id), origins.clone())),
        );
        self.guard_alias_count += source.guard_alias_count;
        self.guard_tests.extend_from_slice(&source.guard_tests);
        self.guard_bindings
            .extend_from_slice(&source.guard_bindings);
        self.selections.extend_from_slice(&source.selections);
        Ok(())
    }
}
