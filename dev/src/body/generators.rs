//! A generated next entry resumes the actual checked generator at its saved yield.
use super::{
    coroutines::{YieldPoint, entry_contract},
    ir::{
        Action, BinaryOperands, Block, BlockId, Body, Local, LocalId, LocalKind, Owner, Place,
        Projection, ProjectionId, ProjectionKind, Rvalue, ScalarId, Selection, Statement,
        Terminator, Value, ValueId, ValueList, VariantId,
    },
    regions::Contract,
};
use crate::{
    lex::token::Punctuation,
    sema::{
        dispatch::GeneratorMethod,
        model::{Declarations, Scalar},
    },
    types::{
        Kind, Primitive, RegionId, Store, TypeId, arguments::Argument, instance::Instance,
        substitute::Bound,
    },
};

const DORMANT: u32 = 0;
const EXHAUSTED: u32 = 1;
const RUNNING: u32 = 2;
const FIRST_YIELD: u32 = 3;

pub(crate) struct Permit {
    selected: GeneratorMethod,
    signature: TypeId,
}
impl Permit {
    pub(crate) const fn instance(&self) -> Instance {
        self.selected.instance()
    }

    pub(crate) fn require_current(&self, types: &Store, body: &Body) -> Result<(), &'static str> {
        let Some(Kind::FunctionItem {
            item, signature, ..
        }) = types.kind(self.selected.instance().ty())
        else {
            return Err("generator entry lost its actual required method");
        };
        if body.instance != Some(self.selected.instance())
            || signature != self.signature
            || !matches!(body.owner, Owner::Function { definition, signature: public, .. }
                if definition.0 == item.0 && public == signature)
            || !matches!(body.locals.first().and_then(|local| types.kind(local.ty)),
                Some(Kind::Reference { referent, mutable: true, .. })
                    if referent == self.selected.generator())
        {
            return Err("generator entry changed its actual selected owner or receiver");
        }
        Ok(())
    }
}

pub(crate) struct Constructed {
    pub(crate) body: Body,
    pub(crate) contract: Contract,
    pub(crate) permit: Permit,
}

struct Interface {
    owner: Owner,
    signature: TypeId,
    receiver: TypeId,
    region: RegionId,
    execution: TypeId,
    result: TypeId,
    some: VariantId,
    none: VariantId,
}

impl Interface {
    fn new(facts: &mut Declarations, selected: GeneratorMethod) -> Result<Self, &'static str> {
        let Some(Kind::FunctionItem {
            item, signature, ..
        }) = facts.types.kind(selected.instance().ty())
        else {
            return Err("generator next lost its actual source method");
        };
        let block = facts
            .generator_iteration(selected.generator())
            .ok_or("generator next lost its checked result family")?;
        if item.0 != block.iteration.next.0 {
            return Err("generator next changed its required declaration");
        }
        let role = block.iteration;
        let item_type = block.item;
        let definition = block.iteration.next;
        let Some(Kind::Function {
            parameters,
            convention,
            unsafe_,
            bound_regions: 1,
            ..
        }) = facts.types.kind(signature)
        else {
            return Err("generator next lost its actual lifetime binder");
        };
        let Some(&[receiver]) = facts.types.list(parameters) else {
            return Err("generator next lost its actual receiver");
        };
        let receiver = Bound::universals(0).apply(&mut facts.types, receiver)?;
        let Some(Kind::Reference {
            region,
            mutable: true,
            referent,
        }) = facts.types.kind(receiver)
        else {
            return Err("generator next lost its mutable receiver");
        };
        if referent != selected.generator() {
            return Err("generator next receiver is a different generator");
        }
        let args = facts.types.intern_arguments(&[Argument::Type(item_type)])?;
        let result = facts.types.intern(Kind::Adt(role.option, args))?;
        let parameters = facts.types.intern_list(&[receiver])?;
        let execution = facts.types.intern(Kind::Function {
            bound_regions: 1,
            parameters,
            result,
            unsafe_,
            convention,
        })?;
        let owner = Owner::Function {
            definition,
            signature,
            execution: Some(execution),
        };
        Ok(Self {
            owner,
            signature,
            receiver,
            region,
            execution,
            result,
            some: role.some,
            none: role.none,
        })
    }
}

pub(crate) fn build(
    facts: &mut Declarations,
    selected: GeneratorMethod,
    original: &Body,
    points: &[YieldPoint],
) -> Result<Constructed, &'static str> {
    let block = facts
        .generator_iteration(selected.generator())
        .ok_or("generator next lost its checked body identity")?;
    if !matches!(original.owner, Owner::GeneratorBody { definition, generator, signature }
        if definition == block.owner && generator == block.result && signature == block.signature)
        || original.instance.is_some()
        || original.result != TypeId::UNIT
    {
        return Err("generator next requires its actual checked authored body");
    }
    let capture_count = block.inputs.len();
    let interface = Interface::new(facts, selected)?;
    let authored = original
        .source
        .source()
        .ok_or("generator next lacks its authored source")?;
    let mut body = Body::new(interface.owner, authored, interface.result);
    body.instance = Some(selected.instance());
    body.storage = Some(super::storage::Facts::new(super::scopes::Facts::synthetic(
        authored.node,
    )));
    let source = body.root_site();
    body.locals.push(Local {
        scope: super::scopes::Id(0),
        storage_parent: None,
        ty: interface.receiver,
        kind: LocalKind::Parameter(0),
        definition: None,
        mutable: false,
        source,
    });
    let places = Places::new(
        &facts.types,
        &mut body,
        original,
        points,
        selected,
        interface.region,
        capture_count,
    )?;
    let mut next = Entry {
        body,
        places,
        some: interface.some,
        none: interface.none,
    };
    next.copy_original(original)?;
    next.emit(original, points)?;
    let body = next.body;
    let contract = entry_contract(&body, interface.execution, 1);
    let permit = Permit {
        selected,
        signature: interface.signature,
    };
    permit.require_current(&facts.types, &body)?;
    Ok(Constructed {
        body,
        contract,
        permit,
    })
}

struct Places {
    state: Place,
    state_type: TypeId,
    locals: Vec<Place>,
}

impl Places {
    fn new(
        types: &Store,
        body: &mut Body,
        original: &Body,
        points: &[YieldPoint],
        selected: GeneratorMethod,
        region: RegionId,
        capture_count: usize,
    ) -> Result<Self, &'static str> {
        let shape = types.storage_head(selected.generator())?;
        let Some(Kind::Tuple(fields)) = types.kind(shape) else {
            return Err("generator next lost its sealed frame tuple");
        };
        let Some((&state_type, fields)) = types.list(fields).and_then(<[_]>::split_first) else {
            return Err("generator next lost its checked state field");
        };
        let frame = project(
            body,
            Place::Local(LocalId(0)),
            selected.generator(),
            ProjectionKind::Dereference {
                region,
                mutable: true,
            },
        )?;
        let state = project(
            body,
            frame,
            state_type,
            ProjectionKind::Field(Selection::Tuple(0)),
        )?;
        let mut saved = vec![None; original.locals.len()];
        let mut slots = fields.iter().copied().enumerate();
        bind_captures(body, frame, original, capture_count, &mut saved, &mut slots)?;
        for &place in points.iter().flat_map(|point| &point.live_after) {
            let Place::Local(id) = place else {
                return Err("generator next requires scalar bindings for suspended storage");
            };
            let local = original
                .locals
                .get(id.0 as usize)
                .ok_or("missing generator binding")?;
            if saved[id.0 as usize].is_some() {
                continue;
            }
            if local.kind != LocalKind::Binding {
                return Err("generator next requires checked local storage");
            }
            saved[id.0 as usize] = Some(frame_slot(body, frame, local.ty, slots.next())?);
        }
        if slots.next().is_some() {
            return Err("generator next lost the owner of a checked suspended field");
        }
        let locals = original
            .locals
            .iter()
            .copied()
            .zip(saved)
            .map(|(local, field)| field.map_or_else(|| stack_binding(types, body, local), Ok))
            .collect::<Result<_, _>>()?;
        Ok(Self {
            state,
            state_type,
            locals,
        })
    }

    fn local(&self, place: Place) -> Result<Place, &'static str> {
        let Place::Local(id) = place else {
            return Err("generator next requires checked scalar local access");
        };
        self.locals
            .get(id.0 as usize)
            .copied()
            .ok_or("generator next lost its checked local storage")
    }
}

fn bind_captures(
    body: &mut Body,
    frame: Place,
    original: &Body,
    count: usize,
    saved: &mut [Option<Place>],
    slots: &mut impl Iterator<Item = (usize, TypeId)>,
) -> Result<(), &'static str> {
    let captures = original
        .locals
        .get(..count)
        .ok_or("generator lost its checked captures")?;
    for (index, (capture, saved)) in captures.iter().zip(saved).enumerate() {
        if capture.kind != LocalKind::Parameter(number(index)?) {
            return Err("generator next changed its checked capture order");
        }
        *saved = Some(frame_slot(body, frame, capture.ty, slots.next())?);
    }
    Ok(())
}

fn frame_slot(
    body: &mut Body,
    frame: Place,
    expected: TypeId,
    slot: Option<(usize, TypeId)>,
) -> Result<Place, &'static str> {
    let (index, ty) = slot.ok_or("generator next lost a checked frame field")?;
    if ty != expected {
        return Err("generator next changed the type of a checked frame field");
    }
    let field = number(index + 1)?;
    project(
        body,
        frame,
        ty,
        ProjectionKind::Field(Selection::Tuple(field)),
    )
}

// These scalars have no destructor, addresses or loan lifetimes. The typed
// resume graph still proves initialization on each incoming state before a read.
fn stack_binding(types: &Store, body: &mut Body, mut local: Local) -> Result<Place, &'static str> {
    if local.kind != LocalKind::Binding
        || !matches!(types.kind(local.ty), Some(Kind::Primitive(primitive))
            if primitive.integer().is_some()
                || matches!(primitive, Primitive::Bool | Primitive::Char | Primitive::F32 | Primitive::F64))
    {
        return Err("generator next requires cleanup-free scalar stack bindings");
    }
    let id = LocalId(number(body.locals.len())?);
    local.scope = super::scopes::Id(0);
    local.storage_parent = id.0.checked_sub(1).map(LocalId);
    // The authored proof already checked each binding. A generated stack slot
    // can serve successive iterations of that binding in the same call.
    local.definition = None;
    local.mutable = true;
    body.locals.push(local);
    Ok(Place::Local(id))
}

/// Every jump enters the first segment of the original block. A suspension
/// enters the following segment of that same block through the state selector.
struct Segments {
    starts: Vec<BlockId>,
    resume: Vec<BlockId>,
}

impl Segments {
    fn new(blocks: usize, points: &[YieldPoint]) -> Result<Self, &'static str> {
        let mut next = points
            .len()
            .checked_add(4)
            .ok_or("generator block count overflow")?;
        let mut starts = Vec::with_capacity(blocks);
        let mut resume = Vec::with_capacity(points.len());
        let mut points = points.iter().peekable();
        for index in 0..blocks {
            let ordinal = BlockId(number(index)?);
            starts.push(BlockId(number(next)?));
            next += 1;
            while points.next_if(|site| site.block == ordinal).is_some() {
                resume.push(BlockId(number(next)?));
                next += 1;
            }
        }
        if points.next().is_some() {
            return Err("generator next lost a checked source block");
        }
        Ok(Self { starts, resume })
    }

    fn block(&self, id: BlockId) -> Result<BlockId, &'static str> {
        self.starts
            .get(id.0 as usize)
            .copied()
            .ok_or("generator next lost an authored successor")
    }
}

struct Entry {
    body: Body,
    places: Places,
    some: VariantId,
    none: VariantId,
}

impl Entry {
    fn copy_original(&mut self, original: &Body) -> Result<(), &'static str> {
        if !original.projections.is_empty()
            || !original.temporaries.is_empty()
            || !original.guards.is_empty()
            || original.assembly.is_some()
        {
            return Err("generator next requires checked relocation of projections or temporaries");
        }
        self.body.scalars.clone_from(&original.scalars);
        self.body.arguments.clone_from(&original.arguments);
        for value in &original.values {
            let kind = match value.kind {
                Rvalue::Read(place) => Rvalue::Read(self.places.local(place)?),
                Rvalue::Yield { .. } if value.ty == TypeId::UNIT => Rvalue::Unit,
                Rvalue::Unit
                | Rvalue::Scalar(_)
                | Rvalue::Unary { .. }
                | Rvalue::Binary { .. }
                | Rvalue::Cast { .. }
                | Rvalue::Constrain(_)
                | Rvalue::Function(_)
                | Rvalue::Reify(_)
                | Rvalue::Call { .. } => value.kind,
                _ => return Err("generator next requires relocation of an authored operation"),
            };
            self.body.values.push(Value { kind, ty: value.ty });
        }
        Ok(())
    }

    fn emit(&mut self, original: &Body, points: &[YieldPoint]) -> Result<(), &'static str> {
        let segments = Segments::new(original.blocks.len(), points)?;
        self.dispatch(&segments)?;
        let mut yields = points.iter().enumerate().peekable();
        for (index, block) in original.blocks.iter().enumerate() {
            let ordinal = BlockId(number(index)?);
            let mut first = block.start;
            let mut resumed = None;
            while let Some((point, site)) = yields.next_if(|(_, site)| site.block == ordinal) {
                let start = self.segment_start(index, resumed)?;
                if site.statement < first || site.statement >= block.end {
                    return Err("generator next lost a checked yield location");
                }
                self.copy_statements(original, first..site.statement)?;
                self.suspend(original, site, number(point)? + FIRST_YIELD)?;
                let returned = self.returned(Some(site.item))?;
                super::build::finish_factory_block(&mut self.body, start, returned)?;
                first = site.statement + 1;
                resumed = Some(site.result);
            }
            let start = self.segment_start(index, resumed)?;
            self.copy_statements(original, first..block.end)?;
            self.complete_block(original, &segments, start, block.terminator)?;
        }
        Ok(())
    }

    fn segment_start(
        &mut self,
        original: usize,
        resumed: Option<ValueId>,
    ) -> Result<u32, &'static str> {
        let start = self.start()?;
        if original == 0 || resumed.is_some() {
            self.set_state(RUNNING)?;
        }
        self.resume_value(resumed);
        Ok(start)
    }

    fn complete_block(
        &mut self,
        original: &Body,
        segments: &Segments,
        start: u32,
        terminator: Terminator,
    ) -> Result<(), &'static str> {
        let terminator = match terminator {
            Terminator::Return(result) => {
                if !matches!(
                    original.values.get(result.0 as usize),
                    Some(Value {
                        ty: TypeId::UNIT,
                        ..
                    })
                ) {
                    return Err("generator next completion changed its unit result");
                }
                self.set_state(EXHAUSTED)?;
                let none = self.returned(None)?;
                return super::build::finish_factory_block(&mut self.body, start, none);
            }
            Terminator::Jump(target) => Terminator::Jump(segments.block(target)?),
            Terminator::FalseEdge { real, imaginary } => Terminator::FalseEdge {
                real: segments.block(real)?,
                imaginary: segments.block(imaginary)?,
            },
            Terminator::Branch { condition, yes, no } => Terminator::Branch {
                condition,
                yes: segments.block(yes)?,
                no: segments.block(no)?,
            },
            Terminator::Panic | Terminator::Unreachable => terminator,
            Terminator::Unwind { .. } | Terminator::UnwindCleanup { .. } | Terminator::Resume => {
                return Err("generator next requires checked exceptional resume paths");
            }
        };
        self.block(start, terminator)
    }

    fn resume_value(&mut self, resumed: Option<ValueId>) {
        if let Some(value) = resumed {
            self.statement(Action::Evaluate(value));
        }
    }

    fn dispatch(&mut self, segments: &Segments) -> Result<(), &'static str> {
        let cases = number(segments.resume.len())?
            .checked_add(2)
            .ok_or("generator state count overflow")?;
        let dormant = segments.block(BlockId(0))?;
        let exhausted = BlockId(cases + 1);
        let stored = self.value(self.places.state_type, Rvalue::Read(self.places.state))?;
        let targets = [exhausted, dormant]
            .into_iter()
            .chain(segments.resume.iter().copied());
        let states = [EXHAUSTED, DORMANT].into_iter().chain(FIRST_YIELD..=cases);
        for (index, (state, target)) in states.zip(targets).enumerate() {
            let start = self.start()?;
            if index == 0 {
                for local in 0..self.body.locals.len() {
                    self.statement(Action::StorageLive(LocalId(number(local)?)));
                }
                for projection in 0..self.body.projections.len() {
                    self.statement(Action::Project(ProjectionId(number(projection)?)));
                }
                self.statement(Action::Evaluate(stored));
            }
            let expected = self.state_value(state)?;
            let condition = self.value(
                TypeId::primitive(Primitive::Bool),
                Rvalue::Binary {
                    operands: BinaryOperands::NotRequired,
                    operator: Punctuation::EqualEqual,
                    left: stored,
                    right: expected,
                },
            )?;
            self.statement(Action::Evaluate(condition));
            self.block(
                start,
                Terminator::Branch {
                    condition,
                    yes: target,
                    no: BlockId(number(index + 1)?),
                },
            )?;
        }
        let start = self.start()?;
        self.block(start, Terminator::Panic)?;
        let none = self.returned(None)?;
        super::build::finish_factory_block(&mut self.body, start, none)
    }

    fn copy_statements(
        &mut self,
        original: &Body,
        range: std::ops::Range<u32>,
    ) -> Result<(), &'static str> {
        for source in &original.statements[range.start as usize..range.end as usize] {
            let action = match source.action {
                Action::Evaluate(value)
                    if !matches!(original.values[value.0 as usize].kind, Rvalue::Yield { .. }) =>
                {
                    Action::Evaluate(value)
                }
                Action::Store { place, value } => Action::Store {
                    place: self.places.local(place)?,
                    value,
                },
                Action::StorageLive(_) | Action::StorageDead(_) | Action::StorageEnd { .. } => {
                    continue;
                }
                _ => return Err("generator next requires relocation of an authored statement"),
            };
            self.body.statements.push(Statement {
                source: source.source,
                action,
            });
        }
        Ok(())
    }

    fn suspend(
        &mut self,
        original: &Body,
        point: &YieldPoint,
        state: u32,
    ) -> Result<(), &'static str> {
        if !matches!(original.statements[point.statement as usize].action,
            Action::Evaluate(id) if id == point.result)
            || !matches!(original.values[point.result.0 as usize].kind,
                Rvalue::Yield { value } if value == point.item)
        {
            return Err("generator next changed the source of its checked yield");
        }
        self.set_state(state)
    }

    fn returned(&mut self, item: Option<ValueId>) -> Result<ValueId, &'static str> {
        let start = number(self.body.arguments.len())?;
        self.body.arguments.extend(item);
        let fields = ValueList {
            start,
            end: number(self.body.arguments.len())?,
        };
        let variant = Some(if item.is_some() { self.some } else { self.none });
        let value = self.value(self.body.result, Rvalue::Aggregate { variant, fields })?;
        self.statement(Action::Evaluate(value));
        Ok(value)
    }

    fn set_state(&mut self, state: u32) -> Result<(), &'static str> {
        let value = self.state_value(state)?;
        self.statement(Action::Store {
            place: self.places.state,
            value,
        });
        Ok(())
    }

    fn state_value(&mut self, state: u32) -> Result<ValueId, &'static str> {
        let scalar = ScalarId(number(self.body.scalars.len())?);
        self.body.scalars.push(Scalar::Integer(u128::from(state)));
        let value = self.value(self.places.state_type, Rvalue::Scalar(scalar))?;
        self.statement(Action::Evaluate(value));
        Ok(value)
    }

    fn start(&self) -> Result<u32, &'static str> {
        number(self.body.statements.len())
    }

    fn block(&mut self, start: u32, terminator: Terminator) -> Result<(), &'static str> {
        self.body.blocks.push(Block {
            start,
            end: self.start()?,
            source: self.body.root_site(),
            terminator,
        });
        Ok(())
    }

    fn statement(&mut self, action: Action) {
        self.body.statements.push(Statement {
            source: self.body.root_site(),
            action,
        });
    }

    fn value(&mut self, ty: TypeId, kind: Rvalue) -> Result<ValueId, &'static str> {
        let id = ValueId(number(self.body.values.len())?);
        self.body.values.push(Value { ty, kind });
        Ok(id)
    }
}

fn project(
    body: &mut Body,
    base: Place,
    ty: TypeId,
    kind: ProjectionKind,
) -> Result<Place, &'static str> {
    let id = ProjectionId(number(body.projections.len())?);
    body.projections.push(Projection { base, kind, ty });
    Ok(Place::Projection(id))
}

fn number(value: usize) -> Result<u32, &'static str> {
    u32::try_from(value).map_err(|_| "generator entry exceeded its indexed graph capacity")
}
