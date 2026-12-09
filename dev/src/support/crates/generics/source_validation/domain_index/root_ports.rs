//! Header and clause roots use their real declaration scope and binder frames.
use super::{Context, DomainIndex, HeaderRef, Work, g, s};

impl DomainIndex<'_, '_> {
    fn definition_roots(&mut self, work: &mut Work) -> Result<(), &'static str> {
        let rows = self.headers.rows();
        for alias in rows.type_aliases() {
            if self
                .headers
                .scopes()
                .scope_row(alias.declaration, work)?
                .is_some()
            {
                self.types.alias_root(self.headers, *alias, work)?;
            } else if !self.types.closed_root(alias.target, work)? {
                return Err("source alias target requires a foreign parameter, frame or body");
            }
        }
        self.alias_normalization_roots(work)?;
        // An impl's result can name only the formals of its own frame.
        for (definition_index, row) in (0_u32..).zip(rows.associated_definitions()) {
            let parent = rows
                .declarations
                .get(row.declaration.0 as usize)
                .and_then(|raw| raw.definition.parent)
                .ok_or("source associated definition has no actual impl parent")?;
            let Some(HeaderRef::Implementation(index)) = self.headers.header(parent, work)? else {
                return Err("source associated definition has no actual impl header");
            };
            let header = &rows.implementations[index as usize];
            let own = self
                .headers
                .scopes()
                .declared_slots(row.declaration, work)?;
            let owner = if own.start == own.end {
                header.scope
            } else {
                row.declaration
            };
            let context = Context {
                owner,
                frame: Some(self.binders.declaration(owner, work)?),
                body: None,
            };
            self.types.root(self.headers, context, row.value, work)?;
            if own.start != own.end {
                let inputs = &rows.cold().associated_definition_inputs;
                work.charge(inputs.len().checked_ilog2().unwrap_or(0) as usize + 1)?;
                if let Some(range) = rows.cold().definition_inputs(definition_index) {
                    self.requirements(context, range, work)?;
                }
            }
        }
        Ok(())
    }

    fn alias_normalization_roots(&self, work: &mut Work) -> Result<(), &'static str> {
        let rows = self.headers.rows();
        let normalizations = &rows.cold().alias_normalizations;
        work.charge(normalizations.len())?;
        let mut previous = None;
        for group in normalizations.chunk_by(|left, right| left.declaration == right.declaration) {
            let owner = group[0].declaration;
            if previous.is_some_and(|previous| previous >= owner.0)
                || self.headers.scopes().scope_row(owner, work)?.is_none()
            {
                return Err("source alias normalizations lack an ordered actual scope");
            }
            previous = Some(owner.0);
            let Some(HeaderRef::TypeAlias(index)) = self.headers.header(owner, work)? else {
                return Err("source alias normalizations lack an actual alias header");
            };
            let target = rows.type_aliases()[index as usize].target;
            let context = Context {
                owner,
                frame: None,
                body: None,
            };
            let mut covers_target = false;
            for row in group {
                if !matches!(
                    rows.types.get(row.target.0 as usize),
                    Some(s::Type::Projection(_))
                ) {
                    return Err("source alias normalization requires an actual projection");
                }
                self.types.root(self.headers, context, row.target, work)?;
                covers_target |= row.target == target;
            }
            if matches!(
                rows.types.get(target.0 as usize),
                Some(s::Type::Projection(_))
            ) && !covers_target
            {
                return Err("source alias normalizations omit the projected target");
            }
        }
        Ok(())
    }

    fn parameter_defaults(&self, context: Context, work: &mut Work) -> Result<(), &'static str> {
        let declared = self.headers.scopes().declared_slots(context.owner, work)?;
        let rows = self.headers.rows();
        let mut defaulted = false;
        for index in declared.start..declared.end {
            work.charge(1)?;
            let formal = s::SlotRef(index);
            let default = rows.slots[index as usize].default;
            let present = default.is_some()
                || s::const_defaults::find(&rows.cold().const_defaults, formal).is_some();
            if defaulted && !present {
                return Err("source generic defaults must follow all required formals");
            }
            defaulted = present;
            if let Some(default) = default {
                self.types
                    .default_root(self.headers, context, s::SlotRef(index), default, work)?;
            }
        }
        Ok(())
    }

    fn nominal_header_roots(&mut self, work: &mut Work) -> Result<(), &'static str> {
        let rows = self.headers.rows();
        for header in &rows.nominals {
            let context = Context {
                owner: header.scope,
                frame: Some(self.binders.declaration(header.declaration, work)?),
                body: None,
            };
            self.types
                .root(self.headers, context, header.self_type, work)?;
            for field in header.fields.slice(&rows.fields)? {
                self.types.root(self.headers, context, field.ty, work)?;
            }
            self.requirements(context, header.inputs, work)?;
            if self.declaration_policies {
                self.parameter_defaults(context, work)?;
            }
        }
        Ok(())
    }

    pub(super) fn header_roots(&mut self, work: &mut Work) -> Result<(), &'static str> {
        let rows = self.headers.rows();
        self.trait_alias_roots(work)?;
        self.nominal_lifetime_roots(work)?;
        self.nominal_header_roots(work)?;
        for header in &rows.traits {
            let context = Context {
                owner: header.scope,
                frame: Some(self.binders.declaration(header.declaration, work)?),
                body: None,
            };
            self.types
                .root(self.headers, context, header.self_type, work)?;
            let Some(s::Type::Parameter(slot)) = rows.types.get(header.self_type.0 as usize) else {
                return Err("source trait Self has no actual parameter slot");
            };
            let actual = rows
                .slots
                .get(slot.0 as usize)
                .ok_or("source trait Self slot is unknown")?;
            if actual.owner != header.self_definition
                || actual.definition != Some(header.self_definition)
                || self
                    .headers
                    .scopes()
                    .complete_type_slots(header.self_definition, work)?
                    != 1
            {
                return Err("source trait Self is not its exact declared binding");
            }
            self.requirements(context, header.inputs, work)?;
            self.bounds(context, header.region_bounds, work)?;
            if self.declaration_policies {
                self.parameter_defaults(context, work)?;
            }
        }
        for header in &rows.implementations {
            let context = Context {
                owner: header.scope,
                frame: Some(self.binders.declaration(header.self_definition, work)?),
                body: None,
            };
            self.types
                .root(self.headers, context, header.self_type, work)?;
            if let Some(application) = header.trait_application {
                self.trait_use(context, application, work)?;
            }
            self.requirements(context, header.inputs, work)?;
            self.bounds(context, header.region_bounds, work)?;
        }
        self.specialization_roots(work)?;
        for header in &rows.associated_types {
            let context = Context {
                owner: header.scope,
                frame: Some(self.binders.declaration(header.declaration, work)?),
                body: None,
            };
            self.types
                .root(self.headers, context, header.projection, work)?;
            self.requirements(context, header.inputs, work)?;
            self.requirements(context, header.bounds, work)?;
        }
        self.definition_roots(work)?;
        self.constant_roots(work)?;
        for projection in &rows.projections {
            self.used_traits[projection.trait_application.0 as usize] = true;
        }
        self.function_roots(work)?;
        self.opaque_declaration_roots(work)?;
        self.closure_header_roots(work)?;
        Ok(())
    }

    fn function_roots(&mut self, work: &mut Work) -> Result<(), &'static str> {
        let rows = self.headers.rows();
        let mut written = rows.cold().written_signatures.iter().peekable();
        for (index, header) in rows.functions.iter().enumerate() {
            self.default_impl_method(index, header, work)?;
            let context = Context {
                owner: header.scope,
                frame: Some(header.original.binder),
                body: None,
            };
            self.signature(context, header.original, work)?;
            if let Some(written) = written.next_if(|row| row.declaration == header.declaration) {
                self.written_signature(context, header, written.signature, work)?;
            }
            self.signature(
                Context {
                    frame: Some(header.callable.binder),
                    ..context
                },
                header.callable,
                work,
            )?;
            self.requirements(context, header.inputs, work)?;
            self.bounds(context, header.regions.bounds, work)?;
            if let Some(receiver) = header.receiver {
                self.types
                    .root(self.headers, context, receiver.base, work)?;
                if receiver.formal as usize >= header.formals.slice(&rows.formals)?.len() {
                    return Err("source receiver is outside its actual formal inputs");
                }
            }
        }
        if written.next().is_some() {
            return Err("source written signature has no function header in order");
        }
        Ok(())
    }

    fn written_signature(
        &mut self,
        context: Context,
        header: &s::FunctionHeader,
        written: g::Signature,
        work: &mut Work,
    ) -> Result<(), &'static str> {
        let parent = header
            .parent
            .ok_or("source written signature requires an override")?;
        let Some(HeaderRef::Implementation(index)) = self.headers.header(parent, work)? else {
            return Err("source written signature requires an override");
        };
        let original = header.original;
        let rows = self.headers.rows();
        if rows.implementations[index as usize]
            .trait_application
            .is_none()
            || written.binder != original.binder
            || written.unsafe_ != original.unsafe_
            || written.convention != original.convention
            || written.variadic != original.variadic
            || written.parameters.slice(&rows.roots)?.len()
                != original.parameters.slice(&rows.roots)?.len()
        {
            return Err("source written signature changed its actual override shape");
        }
        self.signature(context, written, work)
    }

    fn closure_header_roots(&mut self, work: &mut Work) -> Result<(), &'static str> {
        let rows = self.headers.rows();
        let Some(closures) = rows.closures() else {
            return Ok(());
        };
        if !self.declaration_policies {
            return Err("source closure headers require the version-fourteen profile");
        }
        for (index, header) in closures.headers.iter().enumerate() {
            work.charge(1)?;
            let signature_ctx = Context {
                owner: header.owner,
                frame: None,
                body: None,
            };
            let Some(&s::Type::Function(public_sig)) = rows.types.get(header.signature.0 as usize)
            else {
                return Err("source closure header signature is not a function type");
            };
            if header.inherited > header.universals
                || rows
                    .binders
                    .get(public_sig.binder.0 as usize)
                    .is_none_or(|frame| frame.count != header.universals)
            {
                return Err("source closure signature binder differs from its universals");
            }
            self.types
                .root(self.headers, signature_ctx, header.signature, work)?;
            let body_frame_ctx = Context {
                owner: header.owner,
                frame: Some(header.binder),
                body: None,
            };
            if let Some(execution) = header.execution {
                let Some(&s::Type::Function(exec_sig)) =
                    rows.types.get(execution.signature.0 as usize)
                else {
                    return Err("source closure execution signature is not a function type");
                };
                if exec_sig.parameters.slice(&rows.roots)?.is_empty()
                    || rows
                        .binders
                        .get(exec_sig.binder.0 as usize)
                        .is_none_or(|frame| frame.count != execution.universals)
                {
                    return Err("source closure execution signature lost its receiver or binder");
                }
                self.types
                    .root(self.headers, signature_ctx, execution.signature, work)?;
                let Some(&s::Type::Closure(self_ref)) =
                    rows.types.get(execution.self_ty.0 as usize)
                else {
                    return Err("source closure execution self type is not a closure type");
                };
                let self_closure = closures
                    .types
                    .get(self_ref.0 as usize)
                    .ok_or("source closure execution self type is unknown")?;
                if self_closure.closure.0 as usize != index {
                    return Err("source closure execution self type belongs to another closure");
                }
                self.types
                    .root(self.headers, body_frame_ctx, execution.self_ty, work)?;
            }
            if let Some(output) = header.output {
                self.closure_output_roots(closures, header, output, work)?;
            }
        }
        for header in &closures.anonymous {
            work.charge(1)?;
            if let Some(output) = header.output {
                self.anonymous_output_roots(closures, header, output, work)?;
            }
        }
        Ok(())
    }

    fn anonymous_output_roots(
        &self,
        closures: &s::ClosureColumns,
        header: &s::AnonymousHeader,
        output: s::ClosureOutput,
        work: &mut Work,
    ) -> Result<(), &'static str> {
        if output.formation.is_some() || output.creator_only_from.is_some() {
            return Err("source anonymous output cannot carry closure formation data");
        }
        let rows = self.headers.rows();
        let parent_body = rows
            .body_owners
            .get(header.body.0 as usize)
            .and_then(|owner| owner.parent)
            .ok_or("source anonymous output link lacks its enclosing parent body")?;
        let parent_index = self.headers.original_index(parent_body)?;
        let parent_ctx = Context {
            owner: header.owner,
            frame: Some(rows.body_inputs[parent_index].frame),
            body: Some(parent_body),
        };
        let bridges = output.bridges.slice(&closures.anonymous_bridges)?;
        let mut output_count = 0_u32;
        let mut previous_slot = None;
        for bridge in bridges {
            work.charge(1)?;
            if u32::from(bridge.slot) >= output.universals
                || previous_slot.is_some_and(|before| before >= bridge.slot)
            {
                return Err("source anonymous output bridges have invalid or unordered slots");
            }
            self.types
                .region(self.headers, &self.binders, parent_ctx, bridge.parent, work)?;
            if bridge.output {
                output_count = output_count
                    .checked_add(1)
                    .ok_or("source anonymous output revision overflow")?;
            }
            previous_slot = Some(bridge.slot);
        }
        if output_count != output.revision {
            return Err("source anonymous output revision differs from its output bridges");
        }
        Ok(())
    }

    fn closure_output_roots(
        &self,
        closures: &s::ClosureColumns,
        header: &s::ClosureHeader,
        output: s::ClosureOutput,
        work: &mut Work,
    ) -> Result<(), &'static str> {
        let rows = self.headers.rows();
        let parent_body = rows
            .body_owners
            .get(header.body.0 as usize)
            .and_then(|owner| owner.parent)
            .ok_or("source closure output link lacks its enclosing parent body")?;
        let parent_index = self.headers.original_index(parent_body)?;
        let parent_ctx = Context {
            owner: header.owner,
            frame: Some(rows.body_inputs[parent_index].frame),
            body: Some(parent_body),
        };
        let child_ctx = Context {
            owner: header.owner,
            frame: Some(header.binder),
            body: Some(header.body),
        };
        let bridges = output.bridges.slice(&closures.bridges)?;
        let mut output_count = 0_u32;
        let mut previous_slot = None;
        for bridge in bridges {
            work.charge(1)?;
            if u32::from(bridge.slot) >= output.universals
                || previous_slot.is_some_and(|before| before >= bridge.slot)
            {
                return Err("source closure output bridges have invalid or unordered slots");
            }
            self.types
                .region(self.headers, &self.binders, parent_ctx, bridge.parent, work)?;
            if bridge.output {
                output_count = output_count
                    .checked_add(1)
                    .ok_or("source closure output revision overflow")?;
            }
            previous_slot = Some(bridge.slot);
        }
        if output_count != output.revision {
            return Err("source closure output revision differs from its output bridges");
        }
        if let Some(first) = output.creator_only_from
            && (output.revision != 0
                || output.formation.is_some()
                || bridges
                    .last()
                    .is_none_or(|bridge| u32::from(bridge.slot) < first))
        {
            return Err("source closure creator-only boundary disagrees with its bridges");
        }
        if let Some(formation) = output.formation {
            if formation.inherited > output.universals {
                return Err("source closure formation inherited slots exceed output universals");
            }
            let slots = formation.callable_slots.slice(&closures.callable_slots)?;
            work.charge(slots.len())?;
            if slots
                .iter()
                .any(|&slot| !(formation.inherited..output.universals).contains(&u32::from(slot)))
                || slots.windows(2).any(|pair| pair[0] >= pair[1])
            {
                return Err("source closure formation callable slots are out of bounds or order");
            }
            for input in formation.inputs.slice(&closures.formation_inputs)? {
                work.charge(1)?;
                self.types
                    .root(self.headers, child_ctx, input.child, work)?;
                self.types
                    .root(self.headers, parent_ctx, input.parent, work)?;
            }
        }
        Ok(())
    }

    fn opaque_declaration_roots(&mut self, work: &mut Work) -> Result<(), &'static str> {
        let rows = self.headers.rows();
        for opaque in &rows.cold().opaques.declarations {
            work.charge(1)?;
            let Some(HeaderRef::Function(index)) = self.headers.header(opaque.declaration, work)?
            else {
                return Err("source opaque declaration lacks its actual function header");
            };
            let header = &rows.functions[index as usize];
            let context = Context {
                owner: header.scope,
                frame: Some(header.original.binder),
                body: None,
            };
            self.types
                .root(self.headers, context, opaque.application, work)?;
            self.requirements(context, opaque.bounds, work)?;
            if let Some(hidden) = opaque.hidden {
                self.types.root(self.headers, context, hidden, work)?;
            }
        }
        Ok(())
    }

    fn trait_alias_roots(&mut self, work: &mut Work) -> Result<(), &'static str> {
        let rows = self.headers.rows();
        for alias in rows.trait_aliases() {
            let context = Context {
                owner: alias.declaration,
                frame: None,
                body: None,
            };
            self.types
                .root(self.headers, context, alias.self_type, work)?;
            let Some(s::Type::Parameter(slot)) = rows.types.get(alias.self_type.0 as usize) else {
                return Err("source trait alias Self has no actual parameter slot");
            };
            let actual = rows
                .slots
                .get(slot.0 as usize)
                .ok_or("source trait alias Self slot is unknown")?;
            if actual.owner != alias.self_definition
                || actual.definition != Some(alias.self_definition)
                || actual.kind
                    != (s::ParameterKind::Type {
                        sized: s::TypeSizing::MaybeUnsized,
                    })
                || actual.default.is_some()
                || self
                    .headers
                    .scopes()
                    .scope_row(alias.declaration, work)?
                    .is_none_or(|scope| scope.captures != 1)
            {
                return Err("source trait alias Self changed its lexical unsized binding");
            }
            self.requirements(context, alias.inputs, work)?;
        }
        Ok(())
    }
    fn constant_roots(&mut self, work: &mut Work) -> Result<(), &'static str> {
        if !self.declaration_policies {
            return Ok(());
        }
        let rows = self.headers.rows();
        work.charge(rows.constants().len())?;
        if !rows.constants().iter().any(|row| !row.body.evaluated()) {
            return Ok(());
        }
        work.charge(rows.declarations.len())?;
        for (owner, constant) in rows.constant_rows() {
            if constant.body.evaluated() {
                continue;
            }
            let frame = self.binders.declaration_frame(owner, work)?;
            let context = if let Some(frame) = frame {
                Context {
                    owner,
                    frame: Some(frame),
                    body: None,
                }
            } else {
                let parent = rows.declarations[owner.0 as usize]
                    .definition
                    .parent
                    .ok_or("source required constant lost its actual parent")?;
                Context {
                    owner: parent,
                    frame: Some(self.binders.declaration(parent, work)?),
                    body: None,
                }
            };
            self.types.root(self.headers, context, constant.ty, work)?;
        }
        Ok(())
    }
    pub(super) fn signature(
        &self,
        context: Context,
        signature: g::Signature,
        work: &mut Work,
    ) -> Result<(), &'static str> {
        if context.frame != Some(signature.binder) {
            return Err("source signature root lost its actual binder context");
        }
        if signature.convention.named_sysv() && !self.types.checked_calls() {
            return Err("named SysV ABI requires checked calls version seventeen");
        }
        let rows = self.headers.rows();
        super::super::reject_foreign_value(rows, signature.result)?;
        self.types
            .root(self.headers, context, signature.result, work)?;
        for &input in signature.parameters.slice(&rows.roots)? {
            super::super::reject_foreign_value(rows, input)?;
            self.types.root(self.headers, context, input, work)?;
        }
        Ok(())
    }
    fn nominal_lifetime_roots(&self, work: &mut Work) -> Result<(), &'static str> {
        let rows = self.headers.rows();
        let mut previous = None;
        for row in &rows.cold().nominal_region_bounds {
            work.charge(1)?;
            let owner = row.declaration;
            if previous.is_some_and(|id| id >= owner.0)
                || row.bounds.start >= row.bounds.end
                || !matches!(
                    self.headers.header(owner, work)?,
                    Some(HeaderRef::Nominal(_))
                )
            {
                return Err("source nominal lifetime bounds lost their ordered actual owner");
            }
            previous = Some(owner.0);
            let context = Context {
                owner,
                frame: Some(self.binders.declaration(owner, work)?),
                body: None,
            };
            self.bounds(context, row.bounds, work)?;
        }
        Ok(())
    }

    fn requirements(
        &mut self,
        context: Context,
        range: g::Range,
        work: &mut Work,
    ) -> Result<(), &'static str> {
        let rows = self.headers.rows();
        for input in range.slice(&rows.clauses)? {
            work.charge(1)?;
            let inner = if let Some(binder) = input.binder {
                let frame = &rows.binders[binder.0 as usize];
                if frame.parent != context.frame || frame.owner != context.owner {
                    return Err("source clause binder changed its exact declaration context");
                }
                Context {
                    frame: Some(binder),
                    ..context
                }
            } else {
                context
            };
            self.requirement(inner, &input.requirement, work)?;
            if let Some(slot) = input.self_subject {
                let subject = match &input.requirement {
                    s::Requirement::Trait { application, .. } => {
                        rows.trait_applications[application.0 as usize].subject
                    }
                    s::Requirement::TypeOutlives { subject, .. }
                    | s::Requirement::Bootstrap { subject, .. } => *subject,
                    s::Requirement::Outlives(_)
                    | s::Requirement::UnstableFeature(_)
                    | s::Requirement::ProjectionEqual { .. } => {
                        return Err("source regional clause cannot claim a typed Self subject");
                    }
                };
                if rows.types.get(subject.0 as usize) != Some(&s::Type::Parameter(slot)) {
                    return Err("source canonical Self classification has a foreign actual slot");
                }
                self.headers
                    .scopes()
                    .type_argument_position(context.owner, slot, work)?;
                let Some(HeaderRef::Trait(index)) = self.headers.header(context.owner, work)?
                else {
                    return Err("source Self clause belongs to a non-trait header");
                };
                if rows.traits[index as usize].self_type != subject {
                    return Err(
                        "source canonical Self classification names another actual parameter",
                    );
                }
            }
        }
        Ok(())
    }
    pub(super) fn requirement(
        &mut self,
        context: Context,
        requirement: &s::Requirement,
        work: &mut Work,
    ) -> Result<(), &'static str> {
        match requirement {
            s::Requirement::Bootstrap { subject, .. } => {
                if !self.bootstrap_bindings {
                    return Err("bootstrap bound requires its crate body profile");
                }
                self.types.root(self.headers, context, *subject, work)
            }
            s::Requirement::Trait { application, .. } => {
                self.trait_use(context, *application, work)
            }
            s::Requirement::TypeOutlives { subject, shorter } => {
                self.types.root(self.headers, context, *subject, work)?;
                self.types
                    .region(self.headers, &self.binders, context, *shorter, work)
            }
            s::Requirement::Outlives(bound) => self.bound(context, *bound, work),
            s::Requirement::ProjectionEqual { projection, value } => {
                let Some(&s::Type::Projection(id)) =
                    self.headers.rows().types.get(projection.0 as usize)
                else {
                    return Err("source result binding does not name a declared-result projection");
                };
                if self.declaration_policies {
                    let trait_application =
                        self.headers.rows().projections[id.0 as usize].trait_application;
                    self.trait_use(context, trait_application, work)?;
                }
                self.types.root(self.headers, context, *projection, work)?;
                self.types.root(self.headers, context, *value, work)
            }
            // The whole declaration/call input remains in the semantic request plan;
            // this non-type row contributes no fictitious type root.
            s::Requirement::UnstableFeature(name) => work.charge(name.len().saturating_add(1)),
        }
    }
    pub(super) fn bounds(
        &self,
        context: Context,
        range: g::Range,
        work: &mut Work,
    ) -> Result<(), &'static str> {
        for &bound in range.slice(&self.headers.rows().region_bounds)? {
            self.bound(context, bound, work)?;
        }
        Ok(())
    }
    pub(super) fn bound(
        &self,
        context: Context,
        bound: s::RegionBound,
        work: &mut Work,
    ) -> Result<(), &'static str> {
        self.types
            .region(self.headers, &self.binders, context, bound.longer, work)?;
        self.types
            .region(self.headers, &self.binders, context, bound.shorter, work)
    }
}
