use std::io::{self, BufWriter, Write};

use super::super::output::punctuation;
use super::{
    Body, BodyCrate, BodyKind, InitializerKind, Instruction, Local, LocalRole, Place, Projection,
    ProjectionKind, Rvalue, Scalar, Site, SliceProjection, Statement, Terminator, Value, fmt,
};

impl BodyCrate {
    pub(crate) fn write(&self, output: impl Write) -> io::Result<()> {
        let mut out = BufWriter::new(output);
        writeln!(out, "body-crate 1")?;
        self.types.write_table(&mut out, &[])?;
        for fact in &self.regions {
            fact.write(&mut out)?;
        }
        let model = &self.model;
        for (id, body) in model.bodies.iter().enumerate() {
            let Body {
                def,
                source,
                result,
                ..
            } = *body;
            match body.kind {
                BodyKind::Function(signature) => {
                    writeln!(
                        out,
                        "body {id} function def={def} signature={signature} result={result} source={source}"
                    )?;
                }
                BodyKind::Initializer(kind) => {
                    let kind = match kind {
                        InitializerKind::Const => "const",
                        InitializerKind::Static => "static",
                        InitializerKind::StaticMut => "static-mut",
                    };
                    writeln!(
                        out,
                        "body {id} {kind} def={def} result={result} source={source}"
                    )?;
                }
            }
            for (index, local) in model.locals[body.locals.indices()].iter().enumerate() {
                let Local {
                    ty,
                    def,
                    source,
                    storage_parent,
                    role,
                    mutable,
                    ..
                } = *local;
                write!(out, "  local l{index} type={ty} ")?;
                match role {
                    LocalRole::Parameter(i) => write!(out, "parameter={i}")?,
                    LocalRole::Binding { .. } => write!(out, "binding")?,
                    LocalRole::Merge | LocalRole::PatternChoice => write!(out, "merge")?,
                    LocalRole::GuardView(_) => write!(out, "guard-view")?,
                    LocalRole::Temporary(_) => {
                        unreachable!("only executable bodies materialize destructor storage")
                    }
                }
                if let Some(def) = def {
                    write!(out, " def={def}")?;
                }
                write!(out, " mutable={mutable} storage-parent=")?;
                if let Some(parent) = storage_parent {
                    write!(out, "{parent}")?;
                } else {
                    write!(out, "-")?;
                }
                writeln!(out, " source={source}")?;
            }
            if let Some(facts) = model.guard_body(body) {
                for index in facts.guards.indices() {
                    let tests = &model.guards[index].tests;
                    writeln!(out, "  guard {index} tests={}:{}", tests.start, tests.end)?;
                }
                for index in facts.tests.indices() {
                    writeln!(
                        out,
                        "  guard-place {index} {} shallow",
                        model.guard_tests[index]
                    )?;
                }
            }
            for (index, projection) in model.projections[body.projections.indices()]
                .iter()
                .enumerate()
            {
                let Projection { base, ty, kind } = *projection;
                write!(out, "  projection p{index} type={ty} base={base}")?;
                match kind {
                    ProjectionKind::Dereference {
                        region, mutable, ..
                    } => {
                        let region = match region {
                            super::super::Region::Static | super::super::Region::Erased => 0,
                            super::super::Region::Pending(id) => u64::from(id.get()),
                            super::super::Region::Bound { depth, index } => {
                                0x8000_0000 | u64::from(index) | (u64::from(depth) << 32)
                            }
                        };
                        writeln!(out, " dereference region={region} mutable={mutable}")?;
                    }
                    ProjectionKind::Field { selection, .. } => {
                        writeln!(out, " field {selection:?}")?;
                    }
                    ProjectionKind::OwnedDeref { .. } => writeln!(out, " owned dereference")?,
                    ProjectionKind::Index { index, .. } => writeln!(out, " index {index}")?,
                    ProjectionKind::Elements { first, .. }
                    | ProjectionKind::Subarray { first, .. } => writeln!(
                        out,
                        " elements {}",
                        super::super::store::array_length(first)
                    )?,
                    ProjectionKind::Slice(SliceProjection::Index(index)) => {
                        writeln!(out, " slice index={index}")?;
                    }
                    ProjectionKind::Slice(SliceProjection::FromEnd(offset, _)) => {
                        writeln!(out, " slice from-end={offset}")?;
                    }
                    ProjectionKind::Slice(SliceProjection::Subslice(prefix, suffix)) => {
                        writeln!(out, " slice subslice={prefix}:{suffix}")?;
                    }
                    ProjectionKind::Slice(SliceProjection::Range(start, end)) => {
                        writeln!(out, " slice range={start}..{end}")?;
                    }
                }
            }
            for (index, block) in model.blocks[body.blocks.indices()].iter().enumerate() {
                writeln!(out, "  block b{index}:")?;
                for statement in &model.statements
                    [block.statements.start as usize..block.statements.end as usize]
                {
                    self.statement(&mut out, body, statement)?;
                }
                write!(out, "    ")?;
                match block.terminator {
                    Terminator::Jump(block) => write!(out, "jump {block}")?,
                    Terminator::Branch(value, yes, no) => write!(out, "branch {value} {yes} {no}")?,
                    Terminator::Return(value) => write!(out, "return {value}")?,
                    Terminator::FalseEdge(real, imaginary) => {
                        write!(out, "false-edge real={real} imaginary={imaginary}")?;
                    }
                    Terminator::Abort => write!(out, "abort")?,
                    Terminator::Resume => write!(out, "resume")?,
                    Terminator::TerminateUnwind => write!(out, "terminate-unwind")?,
                    Terminator::Invoke(value, normal, cleanup) => {
                        write!(out, "invoke {value} {normal} {cleanup}")?;
                    }
                    Terminator::CheckBounds(projection, normal, cleanup) => {
                        write!(out, "check-bounds {projection} {normal} {cleanup}")?;
                    }
                    Terminator::DropScope(normal, cleanup) => {
                        write!(out, "drop-scope {normal} {cleanup}")?;
                    }
                    Terminator::Yield(value, next) => write!(out, "yield {value} -> {next}")?,
                    Terminator::Unreachable => write!(out, "unreachable")?,
                }
                writeln!(out, " source={}", block.source)?;
            }
            writeln!(out, "end-body")?;
        }
        out.write_all(b"eof ")?;
        self.write_counts(&mut out)?;
        out.flush()
    }

    pub(crate) fn write_counts(&self, mut out: impl Write) -> io::Result<()> {
        let model = &self.model;
        writeln!(
            out,
            "bodies={} locals={} values={} statements={} blocks={}",
            model.bodies.len(),
            model.locals.len(),
            model.values.len(),
            model.statements.len(),
            model.blocks.len()
        )
    }

    fn statement(
        &self,
        out: &mut impl Write,
        body: &Body,
        statement: &Statement,
    ) -> io::Result<()> {
        write!(out, "    ")?;
        match statement.kind {
            Instruction::Live(local) => write!(out, "live {local}")?,
            Instruction::Dead(local) => write!(out, "dead {local}")?,
            Instruction::EndStorage { first, last } => {
                write!(out, "end-storage first={first} last={last}")?;
            }
            Instruction::Store(place, value) => write!(out, "store {place} {value}")?,
            Instruction::Project(projection) => write!(out, "project {projection}")?,
            Instruction::Select(id) => write!(
                out,
                "select {id} anchor={}",
                self.model.projection(body, id).base
            )?,
            Instruction::Probe(place) | Instruction::ProbeValue(place) => {
                write!(out, "probe {place}")?;
            }
            Instruction::Mention(place) => write!(out, "mention {place}")?,
            Instruction::Validate(place) => write!(out, "validate {place}")?,
            Instruction::CaptureInput(place) => write!(out, "capture_input {place}")?,
            Instruction::GuardStart(guard) => write!(out, "guard-start {guard}")?,
            Instruction::GuardUse(view) => write!(
                out,
                "guard-use {}",
                self.model.guard_views[view as usize].guard
            )?,
            Instruction::GuardEnd(guard) => write!(out, "guard-end {guard}")?,
            Instruction::BindView(local, place) => write!(out, "bind-view {local} {place}")?,
            Instruction::Eval(id) => {
                let value = &self.model.values[body.values.first() + id.index()];
                write!(out, "{id} type={} = ", value.ty)?;
                self.value(out, value, body.source)?;
            }
            Instruction::EndTemporary(_)
            | Instruction::TransferTemporary(_)
            | Instruction::EndBorrowedTemporary(_)
            | Instruction::RequireDestruction(_)
            | Instruction::Destroy(_)
            | Instruction::DestroyParts(_)
            | Instruction::DropFlag(..) => {
                unreachable!("only the executable mode selects destruction events")
            }
        }
        writeln!(out, " source={}", statement.source)
    }

    fn value(&self, out: &mut impl Write, value: &Value, source: Site) -> io::Result<()> {
        match value.kind {
            Rvalue::Unit => write!(out, "unit"),
            Rvalue::Aggregate(index) => {
                let aggregate = &self.model.aggregates[index as usize];
                write!(out, "aggregate")?;
                if let Some(variant) = aggregate.variant {
                    write!(out, " variant={variant}")?;
                }
                for (field, value) in &self.model.fields
                    [aggregate.fields.start as usize..aggregate.fields.end as usize]
                {
                    write!(out, " {field}={value}")?;
                }
                Ok(())
            }
            Rvalue::Variant(variant) => write!(out, "variant {variant}"),
            Rvalue::RangeTest(place, range) => write!(out, "range-test {place} range={range}"),
            Rvalue::TextTest(place, text) => write!(out, "text-test {place} text={text}"),
            Rvalue::Length(place) => write!(out, "slice-length {place}"),
            Rvalue::TextLiteral(literal) => write!(out, "text literal={literal}"),
            Rvalue::SliceTest(place, minimum, exact) => {
                write!(out, "slice-test {place} minimum={minimum} exact={exact}")
            }
            Rvalue::Immediate(value) => write!(out, "immediate {value}"),
            Rvalue::VariantTest(place, variant) => {
                write!(out, "is-variant {variant} {place}")
            }
            Rvalue::Repeat(value) => write!(out, "repeat {value}"),
            Rvalue::Scalar(index) => self.scalars[index as usize].write_value(out),
            Rvalue::ImportedScalar(index) => Scalar {
                site: source,
                kind: super::super::ScalarKind::of_type(&self.types, value.ty)
                    .ok_or(crate::source::Missing("scalar value type"))?,
                bits: self.imported_scalars[index as usize],
            }
            .write_value(out),
            Rvalue::ConstParameter(def) => write!(out, "const-param {def}"),
            Rvalue::AggregateArgument(id) => write!(out, "aggregate-argument {id}"),
            Rvalue::InlineConstant(_) | Rvalue::ImportedInline(_) => write!(out, "inline-constant"),
            Rvalue::LayoutOffset(owner, _, count) => {
                write!(out, "layout-offset type={owner} fields={count}")
            }
            Rvalue::Read(place, _) => write!(out, "read {place}"),
            Rvalue::Borrow(place, borrow) => {
                let mutable = borrow.mutable();
                let op = if mutable { "borrow-mut" } else { "borrow" };
                write!(out, "{op} {place}")
            }
            Rvalue::Function(def) => write!(out, "function def={def}"),
            Rvalue::Constant(def) | Rvalue::AssociatedConstant(def, _) => {
                write!(out, "constant def={def}")
            }
            Rvalue::ImportedAssociatedConstant(id) => {
                write!(out, "imported-associated-constant {id}")
            }
            Rvalue::Reify(value) => write!(out, "reify {value}"),
            Rvalue::Constrain(value) => write!(out, "constrain {value}"),
            Rvalue::Unary(op, value, literal) => {
                write!(out, "unary {} {value} literal={literal}", op.spelling())
            }
            Rvalue::Binary(op, left, right) => {
                write!(out, "binary {} {left} {right}", punctuation(op))
            }
            Rvalue::StreamingStore(op, address, vector) => {
                write!(
                    out,
                    "assembly {} {address} {vector}",
                    op.describe().mnemonic
                )
            }
            Rvalue::StreamingLoad(op, address) => {
                write!(out, "assembly {} {address}", op.describe().mnemonic)
            }
            Rvalue::ScalarAssembly(op, inputs) => {
                write!(out, "assembly {}", op.mnemonic())?;
                for input in inputs.into_iter().flatten() {
                    write!(out, " {input}")?;
                }
                Ok(())
            }
            Rvalue::CpuId(leaf, subleaf) => write!(out, "assembly cpuid {leaf} {subleaf}"),
            Rvalue::DivideWide([divisor, low, high]) => {
                write!(out, "assembly div-wide {divisor} {low} {high}")
            }
            Rvalue::MemoryAssembly(op, first) => write!(
                out,
                "assembly {} arguments={first}",
                op.instruction().name()
            ),
            Rvalue::AssemblySymbol(def) => write!(out, "assembly-symbol {}", def.index()),
            Rvalue::InlineAssembly(template, first) => {
                write!(out, "inline-assembly template={template} arguments={first}")
            }
            Rvalue::InlineOutput(assembly, index) => {
                write!(out, "inline-assembly-output {assembly}:{index}")
            }
            Rvalue::FloatAssembly(op, inputs) => write!(out, "assembly {} {inputs:?}", op.name()),
            Rvalue::MaskedAssembly(op, inputs) => {
                let (mnemonic, mode, _) = op.describe();
                write!(out, "assembly {mnemonic} {mode:?}")?;
                for input in inputs.into_iter().flatten() {
                    write!(out, " {input}")?;
                }
                Ok(())
            }
            Rvalue::Cast(kind, value) => write!(out, "cast {kind:?} {value}"),
            Rvalue::Call {
                signature,
                callee,
                args,
                ..
            } => {
                write!(out, "call signature={signature} {callee} [")?;
                for (index, argument) in self.model.call_operands(args).iter().enumerate() {
                    if index != 0 {
                        write!(out, ",")?;
                    }
                    write!(out, "{argument}")?;
                }
                write!(out, "]")
            }
        }
    }
}

impl fmt::Display for Place {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Local(local) => local.fmt(out),
            Self::Static(def) => write!(out, "static:{def}"),
            Self::Projection(projection) => projection.fmt(out),
            Self::Temporary(value) => write!(out, "temporary:{value}"),
        }
    }
}
