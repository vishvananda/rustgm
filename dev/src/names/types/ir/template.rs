use super::{BuildResult, append_base};
use crate::source::{Missing, output_index};
mod caller;
mod frame_control;
use crate::names::metadata::wire_index;
pub(super) use frame_control::write_frame_control;
mod asm_encoding;
mod constant;
mod control;
mod extras;
mod guards;
mod value;

use super::super::metadata::InlinePayload;
use super::super::metadata::{DeclarationReader, InlinePublication, TypeEncoder};
use super::super::regions::Proof;
use super::super::{Graph, NodeLink, ScalarKind, TypedCrate, instances::Instance};
use super::{
    AggregateOp, AggregateValue, ArenaRange, AwaitPoint, BinaryOp, Block, BlockId, Body, BodyKind,
    BorrowKind, CallOperands, Cast, DefId, DereferenceUse, FloatAssembly, Guard, GuardBody,
    GuardView, InitializerKind, Instruction, Local, LocalId, LocalRole, MaskedMove, MemoryAssembly,
    Model, NonZeroU32, Place, Projection, ProjectionId, ProjectionKind, PromotedTemporary, Range,
    ReadKind, Rvalue, ScalarAssembly, Site, SliceProjection, Statement, StreamingMove,
    TemporaryEnd, Terminator, TypeId, Types, UnaryOp, Value, ValueId,
};
use crate::fasthash::HashSet;
use crate::names::metadata::{
    BodyFlavor, Exports, INLINE_ROOT, InlineId, ItemRef, WireResult, Writer,
};
use crate::names::types::store::{Primitive, Shape};

pub(in crate::names::types) struct ImportedBody {
    model: Model,
    pub(in crate::names::types) links: (u32, u32),
    bound_calls: Box<[(u32, MetadataCall)]>,
    aggregate_owners: Vec<(usize, TypeId)>,
    test_owners: Vec<(usize, TypeId)>,
    pub(in crate::names::types) inline: Vec<InlineId>,
    proof: Option<Box<ProofPayload>>,
    generated: Option<Box<GeneratedBodies>>,
}

struct GeneratedBodies {
    control: Option<frame_control::FrameControl>,
    children: Box<[TypeId]>,
}

enum ProofPayload {
    Direct(u32, std::ops::Range<u32>),
    Inline(InlineId),
}

#[derive(Clone, Copy)]
pub(super) enum TemplateProof<'a> {
    Direct(&'a Proof),
    Inline(u32),
}

pub(in crate::names::types) struct BodyDependencies {
    pub(in crate::names::types) links: (u32, u32),
    pub(in crate::names::types) bound_calls: Vec<(u32, MetadataCall)>,
    pub(in crate::names::types) frames: Vec<TypeId>,
}

#[derive(Clone, Copy)]
pub(in crate::names::types) struct MetadataCall {
    pub(in crate::names::types) value: u32,
    pub(in crate::names::types) borrowed: bool,
}

pub(in crate::names::types) struct MetadataChecks<'a> {
    graph: &'a Graph,
    typed: &'a TypedCrate,
    checks: super::flow::Checks<'a>,
    order: Vec<BlockId>,
    proof: Proof,
    loans: super::loans::Verifier,
    alignments: super::super::layout::Alignments,
}

impl<'a> MetadataChecks<'a> {
    pub(in crate::names::types) fn new(graph: &'a Graph, typed: &'a TypedCrate) -> Self {
        let mut checks = super::flow::Checks::new(graph, typed, None);
        checks.enable_borrow_checks();
        checks.enable_destructor_checks();
        Self {
            graph,
            typed,
            checks,
            order: Vec::new(),
            proof: Proof::default(),
            loans: super::loans::Verifier::default(),
            alignments: super::super::layout::Alignments::default(),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct TemplateStart {
    aggregates: u32,
    fields: u32,
    arguments: u32,
    statements: u32,
    promotions: usize,
}

struct Encode<'a> {
    graph: &'a Graph,
    typed: &'a TypedCrate,
    types: &'a mut TypeEncoder,
    exports: &'a mut Exports,
    row: &'a mut Writer,
    source: Site,
    resumable: bool,
    inline: &'a InlinePublication,
    offset_steps: &'a [crate::names::types::layout::OffsetStep],
    guard_indices: [u32; 2],
}

struct Decode<'a, 'g, 'w> {
    typed: &'a mut TypedCrate,
    input: &'a mut DeclarationReader<'g, 'w>,
    bounds: Bounds,
    resumable: bool,
    roots: Option<(HashSet<TypeId>, Vec<TypeId>)>,
    test_owner: Option<TypeId>,
    owner: DefId,
    inline_parent: u32,
    inline: Vec<InlineId>,
    guard_references: [usize; 3],
}

struct BodyHeader {
    def: DefId,
    result: TypeId,
    kind: BodyKind,
    parameters: usize,
    resumable: bool,
    links: (u32, u32),
    collect_roots: bool,
    inline_parent: u32,
}

#[derive(Default)]
struct Bounds {
    parameters: usize,
    locals: usize,
    projections: usize,
    aggregates: usize,
    fields: usize,
    values: usize,
    arguments: usize,
    blocks: usize,
    statements: usize,
}

impl Model {
    pub(super) fn template_start(&self) -> BuildResult<TemplateStart> {
        Ok(TemplateStart {
            aggregates: output_index(self.aggregates.len())?,
            fields: output_index(self.fields.len())?,
            arguments: output_index(self.arguments.len())?,
            statements: output_index(self.statements.len())?,
            promotions: self.promoted_temporaries.len(),
        })
    }

    pub(super) fn bound_call_values(
        &self,
        typed: &TypedCrate,
        start: &TemplateStart,
    ) -> WireResult<crate::fasthash::HashMap<super::NodeId, u32>> {
        let body = self.bodies.last().ok_or("missing bound call body")?;
        let receivers = typed
            .bound_call_receivers
            .as_ref()
            .ok_or("missing bound call receivers")?;
        Ok(self.statements[start.statements as usize..]
            .iter()
            .filter_map(|statement| {
                let Instruction::Eval(value) = statement.kind else {
                    return None;
                };
                (matches!(self.value(body, value).kind, Rvalue::Call { .. })
                    && receivers.contains_key(&body.source.child(statement.source)))
                .then_some((statement.source, value.ordinal()))
            })
            .collect())
    }

    pub(super) fn write_template(
        &self,
        graph: &Graph,
        crate_data: &TypedCrate,
        start: TemplateStart,
        (types, exports, inline): (&mut TypeEncoder, &mut Exports, &InlinePublication),
        row: &mut Writer,
        (proof, resumable): (Option<TemplateProof<'_>>, bool),
    ) -> WireResult<()> {
        let body = self.bodies.last().ok_or("missing encoded template body")?;
        let guards = guards::TemplateGuards::new(self, body)?;
        let mut wire = Encode {
            graph,
            typed: crate_data,
            types,
            exports,
            row,
            source: body.source,
            resumable,
            inline,
            offset_steps: self.offset_steps(),
            guard_indices: guards
                .as_ref()
                .map_or([0, 0], guards::TemplateGuards::indices),
        };
        wire.row.byte(body.flags);
        wire.row.byte(proof.as_ref().map_or(0, TemplateProof::tag));
        let locals = self.locals(body);
        let projections = &self.projections[body.projections.indices()];
        let aggregates = &self.aggregates[start.aggregates as usize..];
        let fields = &self.fields[start.fields as usize..];
        let values = &self.values[body.values.indices()];
        let arguments = &self.arguments[start.arguments as usize..];
        let blocks = self.blocks(body);
        let statements = &self.statements[start.statements as usize..];
        for count in [
            locals.len(),
            projections.len(),
            aggregates.len(),
            fields.len(),
            values.len(),
            arguments.len(),
            blocks.len(),
            statements.len(),
        ] {
            wire.row.count(count)?;
        }
        for local in locals {
            wire.local(local)?;
        }
        for projection in projections {
            wire.projection(projection)?;
        }
        for aggregate in aggregates {
            wire.row.byte(aggregate.variant.is_some().into());
            if let Some(variant) = aggregate.variant {
                wire.variant(variant);
            }
            wire.row.word(aggregate.fields.start - start.fields);
            wire.row.word(aggregate.fields.end - start.fields);
        }
        for aggregate in aggregates {
            let base = aggregate.variant.map_or(0, |variant| {
                self::variant_fields(&crate_data.aggregates, variant).start
            });
            let range = (aggregate.fields.start - start.fields) as usize
                ..(aggregate.fields.end - start.fields) as usize;
            for &(field, value) in &fields[range] {
                wire.row.word(field - base);
                wire.row.count(value.index())?;
            }
        }
        for value in values {
            wire.ty(value.ty);
            wire.value(&value.kind, &start, &self.large_calls)?;
        }
        for &value in arguments {
            wire.row.count(value.index())?;
        }
        for block in blocks {
            let statements = &block.statements;
            let first = statements.start.checked_sub(start.statements);
            let end = statements.end.checked_sub(start.statements);
            let (first, end) = match (first, end) {
                (Some(first), Some(end)) => (first, end),
                _ if statements.is_empty() => (0, 0),
                _ => return Err("metadata block statements precede its body"),
            };
            wire.row.word(first);
            wire.row.word(end);
            wire.terminator(&block.terminator)?;
        }
        for statement in statements {
            wire.statement(statement.kind)?;
        }
        if let Some(proof) = proof {
            self.write_proof(body, start, proof, &mut wire)?;
        }
        self.write_extras(body, start, guards, &mut wire)
    }
}

impl ImportedBody {
    pub(in crate::names::types) fn permits_native_entry(&self) -> bool {
        matches!(
            self.model.bodies[0].hints.0,
            0 | super::super::store::CodegenHints::INLINE
        )
    }

    pub(in crate::names::types) fn signature(&self) -> TypeId {
        let BodyKind::Function(signature) = self.model.bodies[0].kind else {
            unreachable!()
        };
        signature
    }

    pub(in crate::names::types) fn storage(&self) -> usize {
        self.model.retained_storage()
            + std::mem::size_of::<Self>()
            + std::mem::size_of_val(self.inline.as_slice())
            + std::mem::size_of_val(self.bound_calls.as_ref())
            + self.proof.as_deref().map_or(0, std::mem::size_of_val)
            + self.generated.as_deref().map_or(0, |frames| {
                std::mem::size_of_val(frames)
                    + std::mem::size_of_val(frames.children.as_ref())
                    + frames
                        .control
                        .as_ref()
                        .map_or(0, frame_control::FrameControl::extra_storage)
            })
    }

    pub(in crate::names::types) fn source(&self) -> Site {
        self.model.bodies[0].source
    }

    pub(in crate::names::types) fn authored_frames(&self) -> &[TypeId] {
        self.generated
            .as_ref()
            .map_or(&[], |frames| &frames.children)
    }

    pub(in crate::names::types) fn has_bound_calls(&self) -> bool {
        !self.bound_calls.is_empty()
    }
    pub(in crate::names::types) fn verify(
        &self,
        checks: &mut MetadataChecks<'_>,
    ) -> super::super::Result<()> {
        checks.order.clear();
        checks
            .checks
            .body(&self.model, &self.model.bodies[0], &mut checks.order)?;
        if let Some(payload) = &self.proof {
            let site = self.source();
            let error = |message| checks.graph.type_diagnostic(site, message);
            let (krate, range) = payload.locate(checks.typed).map_err(error)?;
            let inputs = checks
                .graph
                .metadata
                .as_deref()
                .ok_or(Missing("imported body metadata"))?;
            let mut row = inputs.artifacts()[krate as usize].row(range);
            checks.proof.read_metadata(&mut row, site).map_err(error)?;
            row.finish().map_err(error)?;
            checks.typed.place_contracts_with_storage(
                checks.graph,
                &self.model,
                &mut checks.proof,
                Some(&mut checks.alignments),
                true,
            )?;
            checks.proof.check(checks.graph, site)?;
            checks
                .loans
                .body(checks.graph, checks.typed, &self.model, &checks.proof, None)?;
        } else if self
            .model
            .values
            .iter()
            .any(|value| matches!(value.kind, Rvalue::Borrow(..)))
        {
            return Err(checks
                .graph
                .type_diagnostic(self.source(), "missing metadata region proof"));
        }
        checks.checks.check_guard_aliases()
    }
    pub(in crate::names::types) fn read(
        typed: &mut TypedCrate,
        def: DefId,
        flavor: BodyFlavor,
        dependencies: BodyDependencies,
        input: &mut DeclarationReader<'_, '_>,
    ) -> WireResult<Self> {
        if flavor.initializer() {
            let result =
                typed.definitions[def.index()].ok_or("metadata initializer has no type")?;
            let header = BodyHeader {
                def,
                result,
                kind: BodyKind::Initializer(InitializerKind::Const),
                parameters: 0,
                resumable: false,
                links: (0, 0),
                collect_roots: false,
                inline_parent: INLINE_ROOT,
            };
            return Self::read_model(typed, &header, input);
        }
        let Shape::Item(_, signature, ..) = typed
            .types
            .get(typed.definitions[def.index()].ok_or("missing metadata definition type")?)
        else {
            return Err("metadata body owner is not callable");
        };
        let Shape::Function {
            binders,
            parameters,
            result,
            unsafe_,
            abi,
            variadic,
        } = typed.types.get(signature)
        else {
            return Err("invalid metadata body signature");
        };
        let (signature, result) = if flavor.async_fn() {
            let (_, output) = typed
                .async_function(def)
                .ok_or("metadata async body has no result contract")?;
            let Shape::Opaque(id, ..) = typed.types.get(result) else {
                return Err("metadata async body does not return an opaque future");
            };
            if id.owner != def {
                return Err("metadata async body does not own its result");
            }
            (signature, output)
        } else if let Some(hidden) = typed
            .opaque_returns
            .as_ref()
            .and_then(|returns| returns.body_result(def))
        {
            let signature = typed.types.intern(Shape::Function {
                binders,
                parameters,
                result: hidden,
                unsafe_,
                abi,
                variadic,
            });
            (signature, hidden)
        } else {
            (signature, result)
        };
        let header = BodyHeader {
            def,
            result,
            kind: BodyKind::Function(signature),
            parameters: typed.types.lists.get(parameters).len(),
            resumable: flavor.resumable(),
            links: dependencies.links,
            collect_roots: flavor.generic,
            inline_parent: INLINE_ROOT,
        };
        let frame = flavor
            .resumable()
            .then(|| frame_control::FrameControl::read(&mut input.row))
            .transpose()?;
        let mut body = Self::read_model(typed, &header, input)?;
        if frame.is_some() || !dependencies.frames.is_empty() {
            body.generated = Some(Box::new(GeneratedBodies {
                control: frame,
                children: dependencies.frames.into_boxed_slice(),
            }));
        }
        if !dependencies.bound_calls.is_empty() {
            let mut values = HashSet::default();
            for &(_, call) in &dependencies.bound_calls {
                let (value, _, borrow) = body
                    .call_receiver(call)
                    .ok_or("invalid metadata bound call value")?;
                if !values.insert(value)
                    || borrow.is_some_and(|ty| !matches!(typed.types.get(ty), Shape::Reference(..)))
                {
                    return Err("invalid metadata bound call receiver");
                }
                if let Some(signature) = body
                    .model
                    .remove_imported_receiver(&mut typed.types, value)?
                    && let Some(template) = typed.templates.get_mut(&def)
                {
                    template.types.push(signature);
                }
            }
        }
        body.bound_calls = dependencies.bound_calls.into_boxed_slice();
        Ok(body)
    }

    pub(in crate::names::types) fn bound_receiver(
        &self,
        link: u32,
    ) -> Option<(u32, TypeId, Option<TypeId>)> {
        let index = self
            .bound_calls
            .binary_search_by_key(&link, |&(link, _)| link)
            .ok()?;
        self.call_receiver(self.bound_calls[index].1)
    }

    fn call_receiver(&self, call: MetadataCall) -> Option<(u32, TypeId, Option<TypeId>)> {
        let Rvalue::Call {
            signature, callee, ..
        } = self.model.values.get(call.value as usize)?.kind
        else {
            return None;
        };
        let borrow = call.borrowed.then(|| self.model.values[callee.index()].ty);
        Some((call.value, signature, borrow))
    }

    pub(in crate::names::types) fn read_inline(
        typed: &mut TypedCrate,
        owner: DefId,
        (parent, result): (u32, TypeId),
        input: &mut DeclarationReader<'_, '_>,
    ) -> WireResult<Self> {
        let header = BodyHeader {
            def: owner,
            result,
            kind: BodyKind::Initializer(InitializerKind::Const),
            parameters: 0,
            resumable: false,
            links: (0, 0),
            collect_roots: false,
            inline_parent: parent,
        };
        Self::read_model(typed, &header, input)
    }

    fn read_model(
        typed: &mut TypedCrate,
        header: &BodyHeader,
        input: &mut DeclarationReader<'_, '_>,
    ) -> WireResult<Self> {
        let source = input.source;
        input.row.proof_regions = input.proof_regions();
        let flags = input.row.byte()?;
        let proof_tag = input.row.byte()?;
        let bounds = Bounds {
            parameters: header.parameters,
            locals: input.row.count(7)?,
            projections: input.row.count(10)?,
            aggregates: input.row.count(9)?,
            fields: input.row.count(8)?,
            values: input.row.count(5)?,
            arguments: input.row.count(4)?,
            blocks: input.row.count(9)?,
            statements: input.row.count(1)?,
        };
        if bounds.blocks == 0 {
            return Err("metadata body has no entry block");
        }
        let roots = header
            .collect_roots
            .then(|| Self::dependency_types(typed, header.links));
        let scalar_start = typed.imported_scalars.len();
        let mut wire = Decode {
            input,
            typed,
            bounds,
            resumable: header.resumable,
            roots,
            test_owner: None,
            owner: header.def,
            inline_parent: header.inline_parent,
            inline: Vec::new(),
            guard_references: [0; 3],
        };
        let mut model = Model::default();
        let mut aggregate_owners = Vec::new();
        let mut test_owners = Vec::new();
        for _ in 0..wire.bounds.locals {
            model.locals.push(wire.local()?);
        }
        for index in 0..wire.bounds.projections {
            model.projections.push(wire.projection(index)?);
        }
        for index in 0..wire.bounds.aggregates {
            let variant = if wire.input.row.boolean()? {
                aggregate_owners.push((index, wire.ty()?));
                Some(wire.input.row.word()?)
            } else {
                None
            };
            let fields = wire.range(wire.bounds.fields)?;
            model.aggregates.push(AggregateValue { variant, fields });
        }
        for _ in 0..wire.bounds.fields {
            model
                .fields
                .push((wire.input.row.word()?, wire.value_id()?));
        }
        let mut repeat_assemblies = Vec::new();
        let mut inline_assemblies = Vec::new();
        for index in 0..wire.bounds.values {
            let ty = wire.ty()?;
            let kind = wire.value(ty, &mut model.large_calls, &mut model.offset_steps)?;
            if header.collect_roots
                && let Rvalue::ImportedAssociatedConstant(id) = kind
            {
                wire.typed
                    .imported_links
                    .push((source, NodeLink::ImportedConstant(id)));
            }
            let value = Value { ty, kind };
            if matches!(kind, Rvalue::StreamingStore(..) | Rvalue::StreamingLoad(..)) {
                wire.check_streaming_value(&value, &model.values)?;
            } else if matches!(kind, Rvalue::ScalarAssembly(..)) {
                wire.check_scalar_assembly(&value, &model.values)?;
            } else if matches!(kind, Rvalue::CpuId(..) | Rvalue::DivideWide(..)) {
                wire.check_assembly_packet(&value, &model.values)?;
            } else if matches!(kind, Rvalue::MaskedAssembly(..)) {
                wire.check_masked_assembly(&value, &model.values)?;
            } else if matches!(kind, Rvalue::FloatAssembly(..)) {
                Decode::check_float_assembly(&value, &model.values)?;
            } else if let Rvalue::MemoryAssembly(op, first) = kind {
                repeat_assemblies.push((index, op, first as usize, ty));
            } else if let Rvalue::InlineAssembly(assembly, first) = kind {
                inline_assemblies.push((index, assembly, first as usize, ty));
            } else if let Rvalue::InlineOutput(packet, index) = kind {
                wire.check_inline_output(ty, packet, index, &model.values)?;
            }
            model.values.push(value);
            if let Some(owner) = wire.test_owner.take() {
                test_owners.push((index, owner));
            }
        }
        for _ in 0..wire.bounds.arguments {
            model.arguments.push(wire.value_id()?);
        }
        for (index, assembly, first, ty) in inline_assemblies {
            wire.check_inline_assembly(assembly, ty, first, (index, &model))?;
        }
        for (index, op, first, ty) in repeat_assemblies {
            let inputs = model
                .arguments
                .get(first..first.saturating_add(op.operands().len()))
                .ok_or("invalid metadata repeat operand range")?;
            wire.check_memory_assembly(op, ty, inputs, &model.values[..index])?;
        }
        for _ in 0..wire.bounds.blocks {
            let statements = wire.range(wire.bounds.statements)?;
            let terminator = wire.terminator()?;
            model.blocks.push(Block {
                statements,
                terminator,
                source: source.node,
            });
        }
        let mut next_live = 0;
        let mut deferred_locals = false;
        for _ in 0..wire.bounds.statements {
            let kind = wire.statement()?;
            if let Instruction::Live(local) = kind
                && local.index() >= next_live
            {
                deferred_locals |= local.index() != next_live;
                next_live += 1;
            }
            model.statements.push(Statement {
                source: source.node,
                kind,
            });
        }
        deferred_locals |= next_live != model.locals.len();
        let proof = wire.read_proof(&mut model, proof_tag)?;
        let (guard_index, hints) = wire.extras(&mut model, header.kind)?;
        if guard_index.is_some() && flags & Body::MOVES == 0 {
            return Err("metadata guard facts require move tracking");
        }
        let body = Body {
            def: header.def,
            source,
            result: header.result,
            kind: header.kind,
            flags,
            deferred_locals,
            portable_reborrows: wire.input.portable_source_body(header.def),
            guard_index,
            hints,
            locals: body_range(model.locals.len())?,
            projections: body_range(model.projections.len())?,
            values: body_range(model.values.len())?,
            blocks: body_range(model.blocks.len())?,
        };
        model.bodies.push(body);
        let mut links = header.links;
        if let Some((mut seen, mut roots)) = wire.roots {
            if header.resumable && seen.insert(header.result) {
                roots.push(header.result);
            }
            links.1 = wire_index(wire.typed.imported_links.len())?;
            wire.typed
                .templates
                .get_mut(&header.def)
                .ok_or("metadata body has no template")?
                .types = roots;
        }
        wire.inline.sort_unstable_by_key(|id| id.ordinal);
        wire.inline.dedup();
        wire.typed.charge_template_storage(std::mem::size_of_val(
            &wire.typed.imported_scalars[scalar_start..],
        ))?;
        Ok(Self {
            model,
            links,
            bound_calls: Box::default(),
            aggregate_owners,
            test_owners,
            inline: wire.inline,
            proof: proof.map(Box::new),
            generated: None,
        })
    }

    fn dependency_types(
        typed: &TypedCrate,
        (first, end): (u32, u32),
    ) -> (HashSet<TypeId>, Vec<TypeId>) {
        let mut seen = HashSet::default();
        let mut roots = Vec::new();
        // Inline initializers can refer to a callable that has no value in the outer CFG.
        for &(_, link) in &typed.imported_links[first as usize..end as usize] {
            match link {
                NodeLink::Callable(ty)
                | NodeLink::BoundCallable(ty)
                | NodeLink::ClosurePointer(ty)
                    if seen.insert(ty) =>
                {
                    roots.push(ty);
                }
                NodeLink::ObjectConversion(inputs) => roots.extend(
                    typed
                        .types
                        .lists
                        .get(inputs)
                        .iter()
                        .copied()
                        .filter(|&ty| seen.insert(ty)),
                ),
                _ => {}
            }
        }
        (seen, roots)
    }

    pub(in crate::names::types) fn resolve_aggregates(
        &mut self,
        typed: &TypedCrate,
    ) -> WireResult<()> {
        let nominal = |ty| {
            let Shape::Aggregate(_, nominal, ..) = typed.types.get(ty) else {
                return Err("invalid metadata nominal operand");
            };
            Ok(&typed.aggregates.nominals[nominal as usize])
        };
        let resolve_variant = |ty, ordinal| {
            let variants = &nominal(ty)?.variants;
            variants
                .start
                .checked_add(ordinal)
                .filter(|variant| variants.contains(variant))
                .ok_or("metadata variant index out of bounds")
        };
        for (index, owner) in std::mem::take(&mut self.aggregate_owners) {
            let aggregate = &mut self.model.aggregates[index];
            let variant =
                resolve_variant(owner, aggregate.variant.ok_or("missing metadata variant")?)?;
            aggregate.variant = Some(variant);
            let variant_fields = variant_fields(&typed.aggregates, variant);
            let fields = aggregate.fields.start as usize..aggregate.fields.end as usize;
            for (field, _) in &mut self.model.fields[fields] {
                *field = variant_fields
                    .start
                    .checked_add(*field)
                    .filter(|field| variant_fields.contains(field))
                    .ok_or("metadata aggregate field index out of bounds")?;
            }
        }
        for value in &mut self.model.values {
            if let Rvalue::Variant(ordinal) = &mut value.kind {
                *ordinal = resolve_variant(value.ty, *ordinal)?;
            }
            if let Rvalue::ImportedAssociatedConstant(id) = value.kind {
                let use_ = typed
                    .traits
                    .constants
                    .as_ref()
                    .ok_or("missing associated constant table")?
                    .imported_use(id);
                if typed
                    .traits
                    .constant_owner(use_.declared.declaration)
                    .is_none()
                    || use_.selected.is_some_and(|dispatch| {
                        typed
                            .traits
                            .constant_owner(dispatch.selected.declaration)
                            .is_none()
                    })
                {
                    return Err("invalid metadata associated constant operand");
                }
            }
        }
        for (index, owner) in std::mem::take(&mut self.test_owners) {
            let Rvalue::VariantTest(_, ordinal) = &mut self.model.values[index].kind else {
                unreachable!()
            };
            *ordinal = resolve_variant(owner, *ordinal)?;
        }
        for projection in &mut self.model.projections {
            if let ProjectionKind::Field {
                owner,
                selection: AggregateOp::Field(field),
            } = &mut projection.kind
            {
                let nominal = nominal(*owner)?;
                let variants = &typed.aggregates.variants
                    [nominal.variants.start as usize..nominal.variants.end as usize];
                let low = variants
                    .first()
                    .ok_or("metadata field requires a nonempty nominal")?
                    .fields
                    .start;
                let high = variants.last().ok_or("empty variant table")?.fields.end;
                *field = low
                    .checked_add(*field)
                    .filter(|field| *field < high)
                    .ok_or("metadata field index out of bounds")?;
            }
        }
        Ok(())
    }

    pub(super) fn append(
        &self,
        typed: &TypedCrate,
        target: &mut Model,
        instance: &Instance,
    ) -> BuildResult<()> {
        let Shape::Function { result, .. } = typed.types.get(instance.signature) else {
            unreachable!()
        };
        self.append_with_result(typed, target, instance, result)?;
        Ok(())
    }

    pub(super) fn append_resume(
        &self,
        typed: &TypedCrate,
        target: &mut Model,
        instance: &Instance,
    ) -> BuildResult<()> {
        self.append_with_result(
            typed,
            target,
            instance,
            instance.ty(self.model.bodies[0].result),
        )?;
        if let Some(&site) = self
            .model
            .caller_definitions
            .as_ref()
            .and_then(|sites| sites.get(&self.model.bodies[0].def))
        {
            target
                .caller_definitions
                .get_or_insert_with(Box::default)
                .insert(instance.symbol, site);
        }
        Ok(())
    }

    fn append_with_result(
        &self,
        typed: &TypedCrate,
        target: &mut Model,
        instance: &Instance,
        result: TypeId,
    ) -> BuildResult<()> {
        let model = &self.model;
        target.scoped_copies.clear();
        let mut body = model.bodies[0].clone();
        body.shift_ranges(target)?;
        let guard_locals = body.guard_index.map(|_| body.locals.first());
        body.def = instance.symbol;
        body.kind = BodyKind::Function(instance.signature);
        body.result = result;
        target.bodies.push(body);
        target
            .locals
            .extend(model.locals.iter().cloned().map(|mut local| {
                local.ty = instance.ty(local.ty);
                local
            }));
        target
            .projections
            .extend(model.projections.iter().cloned().map(|mut projection| {
                projection.ty = instance.ty(projection.ty);
                match &mut projection.kind {
                    ProjectionKind::Field { owner, .. } | ProjectionKind::OwnedDeref { owner } => {
                        *owner = instance.ty(*owner);
                    }
                    ProjectionKind::Elements { array, .. }
                    | ProjectionKind::Subarray { array, .. }
                    | ProjectionKind::Index { array, .. } => *array = instance.ty(*array),
                    _ => {}
                }
                projection
            }));
        let arguments = append_base(&target.arguments, &model.arguments)?;
        let aggregates = append_base(&target.aggregates, &model.aggregates)?;
        let offset_steps = target.extend_offset_steps(model.offset_steps())?;
        let first_value = target.values.len();
        target.promoted_temporaries.extend(
            model
                .promoted_temporaries
                .iter()
                .map(|(&value, &backing)| (first_value + value, backing)),
        );
        let caller_base = output_index(first_value)?;
        target.caller_sites.extend(
            model
                .caller_sites
                .iter()
                .map(|&(value, site)| (caller_base + value, site)),
        );
        if let Some(site) = model
            .caller_definitions
            .as_deref()
            .and_then(|sites| sites.get(&instance.def))
        {
            target
                .caller_definitions
                .get_or_insert_with(Box::default)
                .insert(instance.def, *site);
        }
        target.values.reserve(model.values.len());
        for value in &model.values {
            let ty = instance.ty(value.ty);
            let mut kind = value.kind.specialize(typed, instance, ty)?;
            if let Rvalue::LayoutOffset(_, start, _) = &mut kind {
                *start += offset_steps;
            }
            kind.shift_indices(
                aggregates,
                arguments,
                &model.large_calls,
                &mut target.large_calls,
            )?;
            target.values.push(Value { ty, kind });
        }
        let fields = append_base(&target.fields, &model.fields)?;
        target
            .aggregates
            .extend(model.aggregates.iter().cloned().map(|mut aggregate| {
                super::captured::shift(&mut aggregate.fields, fields);
                aggregate
            }));
        target.fields.extend_from_slice(&model.fields);
        target.arguments.extend_from_slice(&model.arguments);
        for &(_, call) in &self.bound_calls {
            target.specialize_imported_async_call(typed, first_value, call.value)?;
        }
        for (value, signature, adapter) in instance.imported_capture_calls() {
            target.specialize_imported_receiver(
                &typed.types,
                first_value,
                value,
                signature,
                adapter,
            )?;
        }
        target.statement_start = target.statements.len();
        let statements = append_base(&target.statements, &model.statements)?;
        target.reference_operation = None;
        target.guard_decisions.clear();
        target.temporary_ends.clear();
        target
            .blocks
            .extend(model.blocks.iter().cloned().map(|mut block| {
                super::captured::shift(&mut block.statements, statements);
                block
            }));
        if let Some(locals) = guard_locals {
            target.append_imported_guards(model, locals)?;
        } else {
            target.statements.extend_from_slice(&model.statements);
        }
        Ok(())
    }
}

impl ProofPayload {
    fn locate<'a>(&'a self, typed: &'a TypedCrate) -> WireResult<(u32, &'a std::ops::Range<u32>)> {
        match self {
            Self::Direct(krate, range) => Ok((*krate, range)),
            Self::Inline(id) => {
                let value = typed.imported_inline.as_ref().and_then(|rows| rows.get(id));
                if let Some(InlinePayload::Body(body)) = value.map(|inline| &inline.payload)
                    && let Some(Self::Direct(krate, range)) = body.proof.as_deref()
                {
                    Ok((*krate, range))
                } else {
                    Err("invalid shared metadata region proof")
                }
            }
        }
    }
}

impl Model {
    fn specialize_imported_async_call(
        &mut self,
        crate_data: &TypedCrate,
        first_value: usize,
        value: u32,
    ) -> BuildResult<()> {
        let index = first_value + value as usize;
        let types = &crate_data.types;
        let ty = self.values[index].ty;
        let Some(owner) = crate_data.async_closure_owner(types.revealed(ty).unwrap_or(ty)) else {
            return Ok(());
        };
        let Rvalue::Call { callee, args, .. } = self.values[index].kind else {
            unreachable!();
        };
        let receiver = &mut self.values[first_value + callee.index()];
        let Shape::Closure(id, _, _, env) = types.get(types.callable_leaf(receiver.ty)) else {
            return Ok(());
        };
        if id != owner {
            return Ok(());
        }
        let captured = env != crate::names::types::store::UNIT;
        if captured && let Rvalue::Borrow(_, kind) = &mut receiver.kind {
            *kind = BorrowKind::receiver(kind.mutable());
        }
        // Imported bound calls initially list only the written arguments.
        let (first, count) = args.bounds(&self.large_calls);
        self.values[index].kind = self.async_closure_frame(
            crate_data,
            first_value,
            captured.then_some(callee),
            first as usize..(first + count) as usize,
        )?;
        Ok(())
    }

    fn remove_imported_receiver(
        &mut self,
        types: &mut Types,
        value: u32,
    ) -> WireResult<Option<TypeId>> {
        let Rvalue::Call {
            signature,
            callee,
            args,
            ..
        } = &mut self.values[value as usize].kind
        else {
            unreachable!();
        };
        let (first, count) = args.bounds(&self.large_calls);
        if count == 0 || self.arguments[first as usize] != *callee {
            return Ok(None);
        }
        // A body retained for native output can already have a selected
        // receiver. Replay starts with the original callable's inputs.
        let Shape::Function {
            binders,
            parameters,
            result,
            unsafe_,
            abi,
            variadic,
        } = types.get(*signature)
        else {
            return Err("invalid metadata bound call signature");
        };
        let parameters = types
            .lists
            .get(parameters)
            .get(1..)
            .ok_or("missing metadata bound receiver parameter")?
            .to_vec();
        let parameters = types.lists.intern(&parameters);
        *signature = types.intern(Shape::Function {
            binders,
            parameters,
            result,
            unsafe_,
            abi,
            variadic,
        });
        *args = super::CallOperands::new(&mut self.large_calls, first + 1, count - 1)
            .map_err(|missing| missing.0)?;
        Ok(Some(*signature))
    }

    fn specialize_imported_receiver(
        &mut self,
        types: &Types,
        first_value: usize,
        value: u32,
        adjusted: TypeId,
        adapter: Option<DefId>,
    ) -> BuildResult<()> {
        let index = first_value + value as usize;
        let Rvalue::Call {
            signature,
            callee,
            args,
            ..
        } = &mut self.values[index].kind
        else {
            unreachable!()
        };
        let (first, count) = args.bounds(&self.large_calls);
        let old = first as usize..(first + count) as usize;
        *args = super::CallOperands::new(
            &mut self.large_calls,
            output_index(self.arguments.len())?,
            count + 1,
        )?;
        *signature = adjusted;
        let callee = *callee;
        self.arguments.push(callee);
        self.arguments.extend_from_within(old);
        let receiver = &mut self.values[first_value + callee.index()];
        if types.captured_callable(receiver.ty)
            && let Rvalue::Borrow(_, kind) = &mut receiver.kind
        {
            *kind = BorrowKind::receiver(kind.mutable());
        }
        if let Some(adapter) = adapter {
            self.imported_call_targets
                .get_or_insert_with(Box::default)
                .insert(index, adapter);
        }
        Ok(())
    }
}

impl Encode<'_> {
    fn ty(&mut self, ty: TypeId) {
        self.row.word(self.types.index(&self.typed.types, ty));
    }

    fn item(&mut self, def: DefId) {
        self.exports.reference(self.graph, def).write(self.row);
    }

    fn variant(&mut self, variant: u32) {
        let owner = self.typed.aggregates.variants[variant as usize].owner;
        let nominal = &self.typed.aggregates.nominals[owner as usize];
        self.ty(nominal.ty);
        self.row.word(variant - nominal.variants.start);
    }
}

impl Decode<'_, '_, '_> {
    fn ty(&mut self) -> WireResult<TypeId> {
        let ty = self.input.ty(self.typed)?;
        if let Some((seen, roots)) = &mut self.roots
            && seen.insert(ty)
        {
            roots.push(ty);
        }
        Ok(ty)
    }

    fn item(&mut self) -> WireResult<DefId> {
        let item = ItemRef::read(&mut self.input.row)?;
        self.input.item(item)
    }

    fn item_kind(&self, def: DefId) -> crate::names::Kind {
        self.input.item_kind(def)
    }

    fn index(&mut self, bound: usize) -> WireResult<usize> {
        let index = self.input.row.word()? as usize;
        if index >= bound {
            Err("metadata body index out of bounds")
        } else {
            Ok(index)
        }
    }

    fn value_id(&mut self) -> WireResult<ValueId> {
        Ok(ValueId::new(self.index(self.bounds.values)?))
    }

    fn local_id(&mut self) -> WireResult<LocalId> {
        Ok(LocalId::new(self.index(self.bounds.locals)?))
    }

    fn range(&mut self, bound: usize) -> WireResult<Range<u32>> {
        let first = self.input.row.word()?;
        let end = self.input.row.word()?;
        if first > end || end as usize > bound {
            return Err("metadata body range out of bounds");
        }
        Ok(first..end)
    }
}

fn body_range(count: usize) -> WireResult<ArenaRange> {
    Ok(ArenaRange {
        first: 0,
        end: wire_index(count)?,
    })
}

fn variant_fields(
    aggregates: &crate::names::types::aggregates::Aggregates,
    variant: u32,
) -> Range<u32> {
    aggregates.variants[variant as usize].fields.clone()
}
