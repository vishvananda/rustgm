//! The CFG text adapter observes typed records; the executable path never parses it.
use super::ir::{
    Action, Body, FrameVacancyKind, LocalKind, Owner, Place, Program, ProjectionKind, Rvalue,
    Terminator,
};
use crate::{
    sema::{model::InitializerKind, type_view},
    types::Store,
};
use std::io::{self, Write};

/// # Errors
/// Propagates output errors and inconsistent type identities.
pub fn write(program: &Program, types: &Store, out: &mut impl Write) -> io::Result<()> {
    write_with_origins(program, types, super::BodyOrigins::source_only(), out)
}
/// # Errors
/// Rejects missing/foreign imported locations and propagates output failures.
pub fn write_with_origins(
    program: &Program,
    types: &Store,
    origins: super::BodyOrigins<'_>,
    out: &mut impl Write,
) -> io::Result<()> {
    writeln!(out, "body-crate 1")?;
    type_view::types(types, out)?;
    type_view::regions(&program.region_equalities, out)?;
    type_view::body_regions(&program.body_regions, out)?;
    type_view::coercions(&program.coercions, out)?;
    type_view::outlives(&program.outlives, out)?;
    if let Some(pending) = &program.drops {
        super::drops::view::write(program, pending, out)?;
    }
    for (index, body) in program.bodies.iter().enumerate() {
        write!(out, "body {index} ")?;
        match body.owner {
            Owner::AsyncBody {
                identity,
                future,
                signature,
            } => write!(
                out,
                "async-body opaque={} future={} signature={}",
                identity.0, future.0, signature.0
            )?,
            Owner::AsyncApplication {
                identity,
                future,
                signature,
            } => write!(
                out,
                "async-application opaque={} future={} signature={}",
                identity.0, future.0, signature.0
            )?,
            Owner::GeneratorBody {
                definition,
                generator,
                signature,
            } => write!(
                out,
                "generator-body def={} generator={} signature={}",
                definition.0, generator.0, signature.0
            )?,
            Owner::FutureEntry {
                key,
                signature,
                execution,
            } => write!(
                out,
                "future-entry future={} operation={:?} signature={} execution={}",
                key.future.0, key.operation, signature.0, execution.0
            )?,
            Owner::ClosureAdapter { adapter, signature } => write!(
                out,
                "closure-adapter instance={} receiver={} requested={} signature={}",
                adapter.instance().ty().0,
                adapter.receiver().0,
                adapter.requested().name(),
                signature.0
            )?,
            Owner::Closure {
                identity,
                signature,
                execution,
            } => {
                write!(out, "closure id={} signature={}", identity.0, signature.0)?;
                if let Some(execution) = execution {
                    write!(out, " execution={}", execution.0)?;
                }
            }
            Owner::InitializerInstance { instance, .. } => write!(
                out,
                "initializer-instance def={} arguments={}",
                instance.definition.0, instance.arguments.0
            )?,
            Owner::AnonymousConstant => write!(out, "anonymous-const")?,
            Owner::AnonymousInstance(instance) => write!(out, "anonymous-instance {instance}")?,
            Owner::Function {
                definition,
                signature,
                ..
            } => write!(
                out,
                "function def={} signature={}",
                definition.0, signature.0
            )?,
            Owner::Initializer { definition, kind } => {
                let kind = match kind {
                    InitializerKind::Const => "const",
                    InitializerKind::Static { mutable: false } => "static",
                    InitializerKind::Static { mutable: true } => "static-mut",
                };
                write!(out, "{kind} def={}", definition.0)?;
            }
        }
        write!(out, " result={} source=", body.result.0)?;
        origins.body(body.source, out)?;
        writeln!(out)?;
        contents(body, out)?;
        writeln!(out, "end-body")?;
    }
    write!(out, "eof ")?;
    count(program, out)
}
/// # Errors
/// Propagates output errors.
pub fn count(program: &Program, out: &mut impl Write) -> io::Result<()> {
    let mut locals = 0;
    let mut values = 0;
    let mut statements = 0;
    let mut blocks = 0;
    for body in &program.bodies {
        locals += body.locals.len();
        values += body.values.len();
        statements += body.statements.len();
        blocks += body.blocks.len();
    }
    write!(
        out,
        "bodies={} locals={locals} values={values} statements={statements} blocks={blocks}",
        program.bodies.len()
    )?;
    if let Some(pending) = &program.drops {
        write!(
            out,
            " pending-destructors={} drop-sites={} drop-query-steps={}",
            pending.methods.len(),
            pending.bodies.iter().map(|b| b.sites.len()).sum::<usize>(),
            pending.query_steps
        )?;
    }
    writeln!(out)
}
fn assembly_contents(body: &Body, out: &mut impl Write) -> io::Result<()> {
    if let Some(data) = &body.assembly {
        writeln!(
            out,
            "  assembly-data instructions={} templates={} operands={} pieces={} bytes={}",
            data.instructions.len(),
            data.templates.len(),
            data.operands.len(),
            data.pieces.len(),
            data.allocation_bytes()
        )?;
        for (id, instruction) in data.instructions.iter().enumerate() {
            writeln!(
                out,
                "  asm a{id} site={} options={} templates={:?} operands={:?}",
                instruction.site.index(),
                instruction.options,
                instruction.templates,
                instruction.operands
            )?;
        }
        for (id, operand) in data.operands.iter().enumerate() {
            write!(out, "  asm-operand {id}")?;
            match operand.class {
                super::assembly::OperandClass::Register(register) => {
                    write!(out, " register={register:?}")?;
                }
                class => write!(out, " class={class:?}")?,
            }
            writeln!(
                out,
                " input={:?} output={:?} type={:?} late={}",
                operand.input, operand.output, operand.ty, operand.late
            )?;
        }
        for (id, template) in data.templates.iter().enumerate() {
            writeln!(
                out,
                "  asm-template {id} {:?} pieces={:?}",
                template.text, template.pieces
            )?;
        }
        for piece in &data.pieces {
            writeln!(
                out,
                "  asm-piece {}..{} operand={} modifier={}",
                piece.start, piece.end, piece.operand, piece.modifier
            )?;
        }
    }
    Ok(())
}
fn contents(body: &Body, out: &mut impl Write) -> io::Result<()> {
    assembly_contents(body, out)?;
    for (id, local) in body.locals.iter().enumerate() {
        write!(out, "  local l{id} type={} ", local.ty.0)?;
        match local.kind {
            LocalKind::Parameter(index) => write!(out, "parameter={index}")?,
            LocalKind::Variadic => write!(out, "variadic")?,
            LocalKind::Binding => write!(out, "binding")?,
            LocalKind::Merge => write!(out, "merge")?,
            LocalKind::Guard(id) => write!(out, "guard-view={}", id.0)?,
        }
        if let Some(definition) = local.definition {
            write!(out, " def={}", definition.0)?;
        }
        write!(out, " mutable={} storage-parent=", local.mutable)?;
        if let Some(parent) = local.storage_parent {
            write!(out, "l{}", parent.0)?;
        } else {
            write!(out, "-")?;
        }
        writeln!(out, " source={}", local.source.get())?;
    }
    for (id, projection) in body.projections.iter().enumerate() {
        write!(out, "  projection p{id} type={} base=", projection.ty.0)?;
        place(projection.base, out)?;
        match projection.kind {
            ProjectionKind::CaptureBoundary { mutable } => {
                write!(out, " capture-boundary mutable={mutable}")?;
            }
            ProjectionKind::Dereference { region, mutable } => {
                write!(out, " dereference region={} mutable={mutable}", region.0)?;
            }
            ProjectionKind::RawDereference { mutable } => {
                write!(out, " raw-dereference mutable={mutable}")?;
            }
            ProjectionKind::BoxDereference => write!(out, " box-dereference")?,
            ProjectionKind::FutureField(index) => write!(out, " future-field={index}")?,
            ProjectionKind::Field(field) => write!(out, " field={field:?}")?,
            ProjectionKind::UnionField(field) => write!(out, " union-field={field:?}")?,
            ProjectionKind::Index { index, length } => {
                write!(out, " index=v{} length={length}", index.0)?;
            }
            ProjectionKind::IndexParameter { index, length } => {
                write!(out, " index=v{} length=const:{}", index.0, length.0)?;
            }
            ProjectionKind::SliceIndex { index } => write!(out, " slice-index=v{}", index.0)?,
            ProjectionKind::FromEnd { offset, minimum } => {
                write!(out, " from-end={offset} minimum={minimum}")?;
            }
            ProjectionKind::Subslice { prefix, suffix } => {
                write!(out, " subslice={prefix}:{suffix}")?;
            }
            ProjectionKind::ConstantIndex(index) => write!(out, " constant-index={index}")?,
            ProjectionKind::Subarray { start, end } => write!(out, " subarray={start}..{end}")?,
        }
        writeln!(out)?;
    }
    for (id, guard) in body.guards.iter().enumerate() {
        writeln!(
            out,
            "  guard g{id} tested={}:{} views={}:{}",
            guard.tested_start, guard.tested_end, guard.views_start, guard.views_end
        )?;
    }
    for (id, protected) in body.guard_places.iter().enumerate() {
        write!(out, "  guard-place {id} shallow=")?;
        place(*protected, out)?;
        writeln!(out)?;
    }
    blocks(body, out)
}
fn blocks(body: &Body, out: &mut impl Write) -> io::Result<()> {
    for (id, block) in body.blocks.iter().enumerate() {
        writeln!(out, "  block b{id}:")?;
        for statement in body.statements(block) {
            write!(out, "    ")?;
            match statement.action {
                Action::CheckInitialized(source) => {
                    write!(out, "check-initialized ")?;
                    place(source, out)?;
                }
                Action::Mention(source) => {
                    write!(out, "mention ")?;
                    place(source, out)?;
                }
                Action::GuardStart(id) => write!(out, "guard-start g{}", id.0)?,
                Action::GuardUse(id) => write!(out, "guard-use g{}", id.0)?,
                Action::BindView {
                    view,
                    place: source,
                } => {
                    write!(out, "bind-view l{} ", view.0)?;
                    place(source, out)?;
                }
                Action::Select { projection, anchor } => {
                    write!(out, "select p{} anchor=", projection.0)?;
                    place(anchor, out)?;
                }
                Action::FutureDrop(_)
                | Action::FutureDropIf { .. }
                | Action::FutureFlag { .. }
                | Action::FutureTake { .. }
                | Action::FutureSave { .. }
                | Action::FutureAnchor { .. }
                | Action::FutureHole { .. } => future_action(statement.action, out)?,
                Action::Project(id) => write!(out, "project p{}", id.0)?,
                Action::StorageLive(local) => write!(out, "live l{}", local.0)?,
                Action::StorageDead(local) => write!(out, "dead l{}", local.0)?,
                Action::StorageEnd { first, last } => {
                    write!(out, "end-storage first=l{} last=l{}", first.0, last.0)?;
                }
                Action::Store {
                    place: target,
                    value,
                } => {
                    write!(out, "store ")?;
                    place(target, out)?;
                    write!(out, " v{}", value.0)?;
                }
                Action::Evaluate(id) => {
                    let value = &body.values[id.0 as usize];
                    write!(out, "v{} type={} = ", id.0, value.ty.0)?;
                    rvalue(body, value.kind, statement.source, out)?;
                }
            }
            writeln!(out, " source={}", statement.source.get())?;
        }
        write!(out, "    ")?;
        match block.terminator {
            Terminator::Jump(target) => write!(out, "jump b{}", target.0)?,
            Terminator::FalseEdge { real, imaginary } => write!(
                out,
                "false-edge real=b{} imaginary=b{}",
                real.0, imaginary.0
            )?,
            Terminator::Branch { condition, yes, no } => {
                write!(out, "branch v{} b{} b{}", condition.0, yes.0, no.0)?;
            }
            Terminator::Unwind { normal, cleanup } => {
                write!(out, "unwind b{} b{}", normal.0, cleanup.0)?;
            }
            Terminator::UnwindCleanup {
                normal,
                cleanup,
                before,
            } => {
                write!(
                    out,
                    "unwind-cleanup b{} b{} before={before}",
                    normal.0, cleanup.0
                )?;
            }
            Terminator::Resume => write!(out, "resume")?,
            Terminator::Return(value) => write!(out, "return v{}", value.0)?,
            Terminator::Unreachable => write!(out, "unreachable")?,
            Terminator::Panic => write!(out, "panic")?,
        }
        writeln!(out, " source={}", block.source.get())?;
    }
    Ok(())
}
pub(super) fn place(value: Place, out: &mut impl Write) -> io::Result<()> {
    match value {
        Place::Local(id) => write!(out, "l{}", id.0),
        Place::Static(id) => write!(out, "static:{}", id.0),
        Place::Temporary(id) => write!(out, "temporary:v{}", id.0),
        Place::Projection(id) => write!(out, "p{}", id.0),
    }
}
fn rvalue(
    body: &Body,
    value_kind: Rvalue,
    site: super::ir::BodySite,
    out: &mut impl Write,
) -> io::Result<()> {
    match value_kind {
        Rvalue::Union { field, value } => write!(out, "union field={field:?} value=v{}", value.0),
        Rvalue::Aggregate { variant, fields } => {
            write!(out, "aggregate")?;
            if let Some(variant) = variant {
                write!(out, " variant={}", variant.0)?;
            }
            write!(out, " ")?;
            value_list(body, fields, out)
        }
        Rvalue::Repeat { value, .. } => write!(out, "repeat v{}", value.0),
        Rvalue::Await { future, poll, .. } => {
            write!(out, "await v{} poll=v{}", future.0, poll.0)
        }
        Rvalue::Yield { value } => write!(out, "yield v{}", value.0),
        Rvalue::Generator { owner, inputs } => generator(body, owner, inputs, site, out),
        Rvalue::AssemblyOutput { effect, operand } => {
            write!(out, "assembly-output v{} operand={operand}", effect.0)
        }
        Rvalue::Unit => write!(out, "unit"),
        Rvalue::Scalar(id) => type_view::scalar(body.scalars[id.0 as usize], out),
        Rvalue::Length(value) => write_place("length", value, out),
        Rvalue::TextEquals { place: value, text } => {
            write!(out, "text-equals t{} ", text.0)?;
            place(value, out)
        }
        Rvalue::Text(id) => write!(out, "text t{}", id.0),
        Rvalue::Address(value) => write_place("address", value, out),
        Rvalue::Borrow { place: value, .. } | Rvalue::Reborrow { place: value, .. } => {
            write_place(borrow_name(value_kind), value, out)
        }
        Rvalue::Read(value) => write_place("read", value, out),
        Rvalue::IsVariant {
            place: value,
            variant,
        } => {
            write!(out, "is-variant {} ", variant.0)?;
            place(value, out)
        }
        Rvalue::Validate(value) => write_place("validate", value, out),
        Rvalue::Function(id) => write!(out, "function def={}", id.0),
        Rvalue::Constant(id) => write!(out, "constant def={}", id.0),
        Rvalue::InlineInstance(instance) => write!(out, "inline-instance {instance}"),
        Rvalue::InlineConstant(source) => match source {
            crate::body::ir::BodyOrigin::Source(source) => write!(
                out,
                "inline-constant source={}:{}",
                source.file.0,
                source.node.get()
            ),
            crate::body::ir::BodyOrigin::Imported(_) => {
                write!(out, "inline-constant source=imported")
            }
        },
        Rvalue::SourceAssociated(_) => write!(out, "source-associated"),
        Rvalue::AssociatedConstant(instance) => write!(
            out,
            "associated-constant def={} args={}",
            instance.definition.0, instance.arguments.0
        ),
        Rvalue::ConstArgument(id) => write!(out, "const-argument const={}", id.0),
        Rvalue::Reify(value) => write!(out, "reify v{}", value.0),
        Rvalue::Constrain(value) => write!(out, "constrain v{}", value.0),
        Rvalue::Unsize { value, conversion } => unsizing(value, conversion, out),
        Rvalue::Unary {
            operator,
            operand,
            literal,
        } => write!(
            out,
            "unary {} v{} literal={literal}",
            operator.name(),
            operand.0
        ),
        Rvalue::Binary {
            operator,
            left,
            right,
            ..
        } => write!(out, "binary {operator:?} v{} v{}", left.0, right.0),
        Rvalue::Cast { kind, operand, .. } => write!(out, "cast {kind:?} v{}", operand.0),
        Rvalue::Assembly { .. }
        | Rvalue::Invoke { .. }
        | Rvalue::Intrinsic { .. }
        | Rvalue::Call { .. } => call_value(body, value_kind, out),
    }
}

fn generator(
    body: &Body,
    owner: super::ir::DefId,
    inputs: super::ir::ValueList,
    site: super::ir::BodySite,
    out: &mut impl Write,
) -> io::Result<()> {
    let site = body.source.proof_site(site).map_err(io::Error::other)?;
    if let Some(source) = site.source() {
        write!(
            out,
            "generator file={} node={}",
            source.file.0,
            source.node.get()
        )?;
    } else {
        write!(out, "generator def={}", owner.0)?;
    }
    if inputs.start != inputs.end {
        write!(out, " ")?;
        value_list(body, inputs, out)?;
    }
    Ok(())
}
fn write_place(name: &str, value: Place, out: &mut impl Write) -> io::Result<()> {
    write!(out, "{name} ")?;
    place(value, out)
}
fn borrow_name(value: Rvalue) -> &'static str {
    match value {
        Rvalue::Borrow { kind, .. } => match kind {
            super::ir::BorrowKind::TwoPhase => "borrow-two-phase",
            super::ir::BorrowKind::UniqueImmutable => "borrow-unique-immutable",
            super::ir::BorrowKind::Immediate => "borrow",
        },
        Rvalue::Reborrow { mutable: true, .. } => "reborrow-value mutable",
        Rvalue::Reborrow { mutable: false, .. } => "reborrow-value shared",
        _ => "invalid-borrow",
    }
}
fn call_value(body: &Body, value: Rvalue, out: &mut impl Write) -> io::Result<()> {
    let arguments = match value {
        Rvalue::Invoke {
            kind,
            signature,
            arguments,
        } => {
            write!(out, "invoke {} signature={} ", kind.name(), signature.0)?;
            arguments
        }
        Rvalue::Assembly {
            instruction,
            arguments,
        } => {
            write!(out, "assembly instruction={instruction} ")?;
            arguments
        }
        Rvalue::Intrinsic {
            intrinsic,
            instance,
            arguments,
        } => {
            write!(
                out,
                "intrinsic {} instance={} ",
                intrinsic.name(),
                instance.ty().0
            )?;
            arguments
        }
        Rvalue::Call {
            signature,
            callee,
            arguments,
        } => {
            write!(out, "call signature={} v{} ", signature.0, callee.0)?;
            arguments
        }
        _ => return Err(io::Error::other("non-call rvalue passed to call view")),
    };
    value_list(body, arguments, out)
}

fn value_list(body: &Body, list: super::ir::ValueList, out: &mut impl Write) -> io::Result<()> {
    write!(out, "[")?;
    for (index, value) in body.arguments(list).iter().enumerate() {
        if index != 0 {
            write!(out, ",")?;
        }
        write!(out, "v{}", value.0)?;
    }
    write!(out, "]")
}

fn unsizing(
    value: super::ir::ValueId,
    conversion: crate::types::unsizing::Conversion<crate::types::TypeId>,
    out: &mut impl Write,
) -> io::Result<()> {
    match conversion {
        crate::types::unsizing::Conversion::Slice(array) => {
            write!(out, "unsize v{} array={}", value.0, array.0)
        }
        crate::types::unsizing::Conversion::Object { concrete, target } => write!(
            out,
            "object v{} concrete={} target={}",
            value.0, concrete.0, target.0
        ),
        crate::types::unsizing::Conversion::Upcast { source, target } => {
            write!(
                out,
                "upcast v{} source={} target={}",
                value.0, source.0, target.0
            )
        }
        crate::types::unsizing::Conversion::Nominal { source, target } => write!(
            out,
            "nominal-unsize v{} source={} target={}",
            value.0, source.0, target.0
        ),
        crate::types::unsizing::Conversion::Bound { source, target } => write!(
            out,
            "bound-unsize v{} source={} target={}",
            value.0, source.0, target.0
        ),
    }
}

fn future_action(action: Action, out: &mut impl Write) -> io::Result<()> {
    match action {
        Action::FutureDrop(projection) => {
            write!(out, "future-drop p{}", projection.0)?;
        }
        Action::FutureDropIf { projection, flag } => {
            write!(out, "future-drop p{} if=p{}", projection.0, flag.0)?;
        }
        Action::FutureFlag { projection, flag } => {
            write!(out, "future-save-flag p{} to=p{}", projection.0, flag.0)?;
        }
        Action::FutureTake { projection, target } => {
            write!(out, "future-take p{} target=l{}", projection.0, target.0)?;
        }
        Action::FutureAnchor { projection, source } => {
            write!(out, "future-anchor p{} owner=l{}", projection.0, source.0)?;
        }
        Action::FutureSave { projection, source } => {
            write!(out, "future-save p{} source=l{}", projection.0, source.0)?;
        }
        Action::FutureHole {
            projection,
            target,
            kind,
            flag,
        } => {
            write!(out, "future-hole p{} target=l{}", projection.0, target.0)?;
            if kind == FrameVacancyKind::MaybeShallow {
                write!(out, " maybe-shallow")?;
            }
            if let Some(flag) = flag {
                write!(out, " flag=p{}", flag.projection().0)?;
            }
        }
        _ => return Err(io::Error::other("expected generated future storage action")),
    }
    Ok(())
}
