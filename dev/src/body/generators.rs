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
    saved: Vec<Option<Place>>,
}

impl Places {
    fn new(
        types: &Store,
        body: &mut Body,
        original: &Body,
        points: &[YieldPoint],
        selected: GeneratorMethod,
        region: RegionId,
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
            let Some((index, ty)) = slots.next() else {
                return Err("generator next lost a checked suspended field");
            };
            if ty != local.ty || local.kind != LocalKind::Binding {
                return Err("generator next changed the type of a checked suspended field");
            }
            let field = number(index + 1)?;
            saved[id.0 as usize] = Some(project(
                body,
                frame,
                ty,
                ProjectionKind::Field(Selection::Tuple(field)),
            )?);
        }
        if slots.next().is_some() {
            return Err("generator next lost the owner of a checked suspended field");
        }
        Ok(Self {
            state,
            state_type,
            saved,
        })
    }

    fn local(&self, place: Place) -> Result<Place, &'static str> {
        let Place::Local(id) = place else {
            return Err("generator next requires checked scalar local access");
        };
        self.saved
            .get(id.0 as usize)
            .copied()
            .flatten()
            .ok_or("generator next needs stack storage for a binding confined to one resume")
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
        let [block] = original.blocks.as_slice() else {
            return Err("generator next requires a checked multi-block resume transform");
        };
        let Terminator::Return(result) = block.terminator else {
            return Err("generator next lost its authored completion");
        };
        if !matches!(
            original.values.get(result.0 as usize),
            Some(Value {
                ty: TypeId::UNIT,
                ..
            })
        ) {
            return Err("generator next completion changed its unit result");
        }
        self.dispatch(points.len())?;
        let mut first = block.start;
        let mut resumed = None;
        for (index, point) in points.iter().enumerate() {
            let start = self.start()?;
            if point.block != BlockId(0) || point.statement < first || point.statement >= block.end
            {
                return Err("generator next lost a checked yield location");
            }
            self.set_state(RUNNING)?;
            self.resume_value(resumed);
            self.copy_statements(original, first..point.statement)?;
            self.suspend(original, point, number(index)? + FIRST_YIELD)?;
            let returned = self.returned(Some(point.item))?;
            super::build::finish_factory_block(&mut self.body, start, returned)?;
            first = point.statement + 1;
            resumed = Some(point.result);
        }
        let start = self.start()?;
        self.set_state(RUNNING)?;
        self.resume_value(resumed);
        self.copy_statements(original, first..block.end)?;
        self.set_state(EXHAUSTED)?;
        let none = self.returned(None)?;
        super::build::finish_factory_block(&mut self.body, start, none)
    }

    fn resume_value(&mut self, resumed: Option<ValueId>) {
        if let Some(value) = resumed {
            self.statement(Action::Evaluate(value));
        }
    }

    fn dispatch(&mut self, yields: usize) -> Result<(), &'static str> {
        let cases = number(yields)?
            .checked_add(2)
            .ok_or("generator state count overflow")?;
        let segments = cases
            .checked_add(2)
            .ok_or("generator block count overflow")?;
        let stored = self.value(self.places.state_type, Rvalue::Read(self.places.state))?;
        let mut states = [EXHAUSTED, DORMANT].into_iter().chain(FIRST_YIELD..=cases);
        for index in 0..cases {
            let start = self.start()?;
            let state = states.next().ok_or("generator dispatcher lost a state")?;
            if index == 0 {
                self.statement(Action::StorageLive(LocalId(0)));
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
            let target = if index == 0 {
                cases + 1
            } else {
                segments + index - 1
            };
            self.block(
                start,
                Terminator::Branch {
                    condition,
                    yes: BlockId(target),
                    no: BlockId(index + 1),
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
