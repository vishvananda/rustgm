use super::{
    AwaitPoint, Block, BlockId, Body, HashSet, Instruction, LocalId, LocalRole, Model, Place,
    ProjectionKind, ReadKind, Rvalue, SliceProjection, Terminator, TypedCrate, ValueId, future,
};

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(in crate::names::types::ir) enum Storage {
    Local(LocalId),
    Value(ValueId),
}

#[derive(Default)]
struct BlockFacts {
    predecessors: Vec<BlockId>,
    definitions: HashSet<Storage>,
    uninitialized: HashSet<LocalId>,
}

#[derive(Default)]
pub(super) struct Work {
    blocks: Vec<BlockFacts>,
    // Demand is seeded only by reads before the first definition in a block.
    pending: Vec<(Storage, BlockId)>,
    seen: HashSet<(Storage, BlockId)>,
    saved: HashSet<Storage>,
    ordered: Vec<Storage>,
    pinned: Vec<Storage>,
    reloads: Vec<(BlockId, ValueId)>,
    reachable: Vec<BlockId>,
    visited: Vec<bool>,
    projected_writes: Vec<(Storage, BlockId)>,
    owned: HashSet<Storage>,
    addressed: HashSet<Storage>,
    address_definitions: HashSet<(Storage, BlockId)>,
    address_boundaries: HashSet<(Storage, BlockId)>,
    pending_owners: Vec<Option<LocalId>>,
}

impl Work {
    pub(super) fn frame_fields(
        &mut self,
        typed: &TypedCrate,
        model: &Model,
        body: &Body,
        awaits: Option<&[AwaitPoint]>,
    ) -> usize {
        let blocks = model.blocks(body);
        self.blocks.resize_with(blocks.len(), BlockFacts::default);
        for facts in &mut self.blocks {
            facts.predecessors.clear();
            facts.definitions.clear();
            facts.uninitialized.clear();
        }
        self.seen.clear();
        self.saved.clear();
        self.ordered.clear();
        self.pinned.clear();
        self.reloads.clear();
        self.reachable.clear();
        self.visited.clear();
        self.projected_writes.clear();
        self.addressed.clear();
        self.address_definitions.clear();
        self.address_boundaries.clear();
        self.pending_owners.clear();
        self.visited.resize(blocks.len(), false);

        self.reachable.push(BlockId::new(0));
        self.visited[0] = true;
        let mut cursor = 0;
        let mut states = 2; // Initial, complete, and running precede the yield states.
        while let Some(&block) = self.reachable.get(cursor) {
            cursor += 1;
            let terminator = blocks[block.index()].terminator;
            states += usize::from(matches!(terminator, Terminator::Yield(..)));
            for next in real_successors(terminator).into_iter().flatten() {
                self.blocks[next.index()].predecessors.push(block);
                if !std::mem::replace(&mut self.visited[next.index()], true) {
                    self.reachable.push(next);
                }
            }
        }
        if states == 2 {
            return states;
        }
        if let Some(awaits) = awaits {
            self.save_pending_owners(typed, model, body, awaits);
            // An address can escape through a call with a raw or scalar
            // result. Its storage must remain pinned until the lexical end.
            for value in &model.values[body.values.indices()] {
                if let Rvalue::Borrow(place, _) = value.kind
                    && let Some(storage) = addressed_storage(model, body, place)
                {
                    self.addressed.insert(storage);
                }
            }
        }
        for &block in &self.reachable {
            let data = &blocks[block.index()];
            let facts = &mut self.blocks[block.index()];
            let mut uses = Uses {
                typed,
                model,
                body,
                block,
                definitions: &mut facts.definitions,
                uninitialized: &mut facts.uninitialized,
                pending: &mut self.pending,
                projected_writes: &mut self.projected_writes,
                addressed: &self.addressed,
                address_definitions: &mut self.address_definitions,
                address_boundaries: &mut self.address_boundaries,
            };
            for statement in model.statements(data) {
                uses.statement(statement.kind);
            }
            match data.terminator {
                Terminator::Return(value)
                | Terminator::Branch(value, ..)
                | Terminator::Yield(value, _)
                | Terminator::Invoke(value, ..) => uses.value(value),
                _ => {}
            }
        }
        self.reloads
            .extend(self.pending.iter().filter_map(|&(storage, block)| {
                let Storage::Value(value) = storage else {
                    return None;
                };
                Some((block, value))
            }));
        while let Some((storage, block)) = self.pending.pop() {
            if !self.seen.insert((storage, block)) {
                continue;
            }
            for &previous in &self.blocks[block.index()].predecessors {
                let facts = &self.blocks[previous.index()];
                if matches!(blocks[previous.index()].terminator, Terminator::Yield(..))
                    && !matches!(storage, Storage::Local(local) if facts.uninitialized.contains(&local))
                {
                    self.saved.insert(storage);
                }
                if !facts.definitions.contains(&storage) {
                    self.pending.push((storage, previous));
                }
            }
        }
        self.remove_empty_storage(typed, model, body);
        self.ordered.extend(self.saved.iter().copied());
        self.ordered.sort_unstable();
        self.retain_live_addresses(blocks);
        self.pinned.sort_unstable();

        states
    }

    fn save_pending_owners(
        &mut self,
        typed: &TypedCrate,
        model: &Model,
        body: &Body,
        awaits: &[AwaitPoint],
    ) {
        let locals = model.locals(body);
        for (index, local) in locals.iter().enumerate() {
            let owner = if !matches!(
                local.role,
                LocalRole::GuardView(_) | LocalRole::Parameter(future::RESUME_PARAMETER)
            ) && model.storage_needs_drop(&typed.types, local.ty)
            {
                Some(LocalId::new(index))
            } else {
                local
                    .storage_parent
                    .and_then(|parent| self.pending_owners[parent.index()])
            };
            self.pending_owners.push(owner);
        }
        // Cancellation observes initialized owners even if a continuation
        // diverges before it reaches any ordinary cleanup or use.
        for point in awaits
            .iter()
            .filter(|point| self.visited[point.pending.index()])
        {
            let mut owner = self.pending_owners[point.child.index()];
            while let Some(local) = owner {
                if !self.saved.insert(Storage::Local(local)) {
                    break;
                }
                owner = locals[local.index()]
                    .storage_parent
                    .and_then(|parent| self.pending_owners[parent.index()]);
            }
        }
    }

    pub(super) fn pending_owners(&self) -> &[Option<LocalId>] {
        &self.pending_owners
    }

    fn retain_live_addresses(&mut self, blocks: &[Block]) {
        self.seen.clear();
        self.pending.extend(self.address_definitions.drain());
        while let Some((storage, block)) = self.pending.pop() {
            if self.saved.contains(&storage) || !self.seen.insert((storage, block)) {
                continue;
            }
            let terminator = blocks[block.index()].terminator;
            if matches!(terminator, Terminator::Yield(..)) {
                self.saved.insert(storage);
                self.pinned.push(storage);
                continue;
            }
            for next in real_successors(terminator).into_iter().flatten() {
                if !self.address_boundaries.contains(&(storage, next)) {
                    self.pending.push((storage, next));
                }
            }
        }
    }

    fn remove_empty_storage(&mut self, typed: &TypedCrate, model: &Model, body: &Body) {
        self.owned.clear();
        self.owned
            .extend(self.saved.iter().copied().filter(|&storage| {
                matches!(storage, Storage::Local(local) if model.storage_needs_drop(
                    &typed.types, model.locals(body)[local.index()].ty
                ))
            }));
        if self.owned.is_empty() {
            return;
        }
        // Cleanup reads can reach an earlier suspend even though the slot's
        // owner has already moved out on every incoming path. Propagate
        // possible initialization from writes only for those saved slots.
        self.seen.clear();
        let initialized = |&(storage, block): &(Storage, BlockId)| {
            self.owned.contains(&storage)
                && !matches!(storage, Storage::Local(local) if self.blocks[block.index()].uninitialized.contains(&local))
        };
        self.pending.extend(
            self.reachable
                .iter()
                .flat_map(|&block| {
                    self.blocks[block.index()]
                        .definitions
                        .iter()
                        .map(move |&storage| (storage, block))
                })
                .filter(initialized),
        );
        self.pending
            .extend(self.projected_writes.drain(..).filter(initialized));
        let blocks = model.blocks(body);
        while let Some((storage, block)) = self.pending.pop() {
            if !self.owned.contains(&storage) || !self.seen.insert((storage, block)) {
                continue;
            }
            let terminator = blocks[block.index()].terminator;
            if matches!(terminator, Terminator::Yield(..)) {
                self.owned.remove(&storage);
            } else {
                for next in real_successors(terminator).into_iter().flatten() {
                    let facts = &self.blocks[next.index()];
                    if !matches!(storage, Storage::Local(local) if facts.uninitialized.contains(&local))
                    {
                        self.pending.push((storage, next));
                    }
                }
            }
        }
        self.saved.retain(|storage| !self.owned.contains(storage));
    }

    pub(super) fn saved(&self) -> &[Storage] {
        &self.ordered
    }

    pub(super) fn pinned(&self) -> &[Storage] {
        &self.pinned
    }

    pub(super) fn reachable(&self, block: BlockId) -> bool {
        self.visited[block.index()]
    }

    pub(super) fn reloads(
        &mut self,
        fields: &[Storage],
        first_pinned: usize,
    ) -> &[(BlockId, ValueId)] {
        self.reloads.retain(|&(_, value)| {
            frame_slot(fields, first_pinned, Storage::Value(value)).is_some()
        });
        self.reloads.sort_unstable();
        self.reloads.dedup();
        &self.reloads
    }
}

pub(super) fn frame_slot(fields: &[Storage], first_pinned: usize, slot: Storage) -> Option<usize> {
    let (ordinary, pinned) = fields.split_at(first_pinned);
    ordinary.binary_search(&slot).ok().or_else(|| {
        pinned
            .binary_search(&slot)
            .ok()
            .map(|index| index + first_pinned)
    })
}

fn addressed_storage(model: &Model, body: &Body, mut place: Place) -> Option<Storage> {
    loop {
        match place {
            Place::Local(local) => {
                return Some(match model.locals(body)[local.index()].role {
                    LocalRole::Temporary(Some(value)) => Storage::Value(value),
                    _ => Storage::Local(local),
                });
            }
            Place::Temporary(value) => return Some(Storage::Value(value)),
            Place::Static(_) => return None,
            Place::Projection(id) => {
                let projection = model.projection(body, id);
                if matches!(projection.kind, ProjectionKind::Dereference { .. }) {
                    return None;
                }
                place = projection.base;
            }
        }
    }
}

fn real_successors(terminator: Terminator) -> [Option<BlockId>; 2] {
    match terminator {
        Terminator::FalseEdge(real, _) => [Some(real), None],
        _ => terminator.successors(),
    }
}

struct Uses<'a> {
    typed: &'a TypedCrate,
    model: &'a Model,
    body: &'a Body,
    block: BlockId,
    definitions: &'a mut HashSet<Storage>,
    uninitialized: &'a mut HashSet<LocalId>,
    pending: &'a mut Vec<(Storage, BlockId)>,
    projected_writes: &'a mut Vec<(Storage, BlockId)>,
    addressed: &'a HashSet<Storage>,
    address_definitions: &'a mut HashSet<(Storage, BlockId)>,
    address_boundaries: &'a mut HashSet<(Storage, BlockId)>,
}

impl Uses<'_> {
    fn read(&mut self, storage: Storage) {
        if !self.definitions.contains(&storage) {
            self.pending.push((storage, self.block));
        }
    }

    fn value(&mut self, value: ValueId) {
        self.read(Storage::Value(value));
    }

    fn place(&mut self, mut place: Place) {
        loop {
            match place {
                Place::Local(local) => {
                    if let LocalRole::Temporary(Some(value)) =
                        self.model.locals(self.body)[local.index()].role
                    {
                        self.value(value);
                    }
                    return self.read(Storage::Local(local));
                }
                Place::Temporary(value) => return self.value(value),
                Place::Static(_) => return,
                Place::Projection(id) => {
                    let projection = self.model.projection(self.body, id);
                    match projection.kind {
                        ProjectionKind::Index { index, .. } => self.value(index),
                        ProjectionKind::Slice(SliceProjection::Range(start, end)) => {
                            self.value(start);
                            self.value(end);
                        }
                        _ => {}
                    }
                    place = projection.base;
                }
            }
        }
    }

    fn statement(&mut self, statement: Instruction) {
        match statement {
            Instruction::Eval(value) => {
                self.eval(value);
                self.definitions.insert(Storage::Value(value));
            }
            Instruction::Live(local) => {
                self.end_address(Storage::Local(local));
                if matches!(
                    self.model.locals(self.body)[local.index()].role,
                    LocalRole::Parameter(_)
                ) {
                    self.definitions.insert(Storage::Local(local));
                } else {
                    self.uninitialize(local);
                }
            }
            Instruction::TransferTemporary(local) => self.uninitialize(local),
            Instruction::Dead(local) => self.end_local(local),
            Instruction::EndStorage { first, last } => {
                let mut local = Some(last);
                while let Some(id) = local.filter(|&id| id >= first) {
                    self.end_local(id);
                    local = self.model.locals(self.body)[id.index()].storage_parent;
                }
            }
            Instruction::Store(place, value) => {
                self.value(value);
                if let Place::Local(local) = place {
                    self.uninitialized.remove(&local);
                    self.definitions.insert(Storage::Local(local));
                } else {
                    self.place(place);
                    self.projected_write(place);
                }
            }
            Instruction::Project(id) | Instruction::Select(id) => self.place(Place::Projection(id)),
            Instruction::BindView(local, place) => {
                self.place(place);
                self.uninitialized.remove(&local);
                self.definitions.insert(Storage::Local(local));
            }
            Instruction::Probe(place)
            | Instruction::ProbeValue(place)
            | Instruction::Validate(place)
            | Instruction::CaptureInput(place) => self.place(place),
            Instruction::EndTemporary(value) => {
                self.end_address(Storage::Value(value));
                if self
                    .model
                    .storage_needs_drop(&self.typed.types, self.model.value(self.body, value).ty)
                {
                    self.value(value);
                }
            }
            Instruction::RequireDestruction(local) => self.read(Storage::Local(local)),
            _ => {}
        }
    }

    fn end_local(&mut self, id: LocalId) {
        let local = &self.model.locals(self.body)[id.index()];
        let storage = Storage::Local(id);
        self.end_address(storage);
        if let LocalRole::Temporary(Some(value)) = local.role {
            self.end_address(Storage::Value(value));
        }
        if self.model.storage_needs_drop(&self.typed.types, local.ty)
            && !self.uninitialized.contains(&id)
        {
            self.read(storage);
        }
        self.uninitialize(id);
    }

    fn end_address(&mut self, storage: Storage) {
        if self.addressed.contains(&storage) {
            let fact = (storage, self.block);
            self.address_boundaries.insert(fact);
            self.address_definitions.remove(&fact);
        }
    }

    fn projected_write(&mut self, mut place: Place) {
        while let Place::Projection(id) = place {
            place = self.model.projection(self.body, id).base;
        }
        if let Place::Local(local) = place
            && self.model.storage_needs_drop(
                &self.typed.types,
                self.model.locals(self.body)[local.index()].ty,
            )
        {
            self.uninitialized.remove(&local);
            self.projected_writes
                .push((Storage::Local(local), self.block));
        }
    }

    fn uninitialize(&mut self, id: LocalId) {
        self.definitions.insert(Storage::Local(id));
        // Only a destructor can observe an uninitialized slot. Ordinary
        // reads already passed move checking on the authored CFG.
        if self.model.storage_needs_drop(
            &self.typed.types,
            self.model.locals(self.body)[id.index()].ty,
        ) {
            self.uninitialized.insert(id);
        }
    }

    fn eval(&mut self, id: ValueId) {
        match self.model.value(self.body, id).kind {
            Rvalue::Read(place @ Place::Local(local), ReadKind::Move) => {
                self.place(place);
                self.uninitialize(local);
            }
            Rvalue::Borrow(place, _) => {
                if !self.addressed.is_empty()
                    && let Some(storage) = addressed_storage(self.model, self.body, place)
                {
                    self.address_definitions.insert((storage, self.block));
                }
                self.place(place);
            }
            Rvalue::Read(place, _)
            | Rvalue::VariantTest(place, _)
            | Rvalue::RangeTest(place, _)
            | Rvalue::SliceTest(place, ..)
            | Rvalue::Length(place)
            | Rvalue::TextTest(place, _) => self.place(place),
            Rvalue::Repeat(value)
            | Rvalue::Reify(value)
            | Rvalue::Constrain(value)
            | Rvalue::Unary(_, value, _)
            | Rvalue::Cast(_, value)
            | Rvalue::InlineOutput(value, _)
            | Rvalue::StreamingLoad(_, value) => self.value(value),
            Rvalue::Binary(_, left, right)
            | Rvalue::CpuId(left, right)
            | Rvalue::StreamingStore(_, left, right) => {
                self.value(left);
                self.value(right);
            }
            Rvalue::Aggregate(index) => {
                let fields = self.model.aggregates[index as usize].fields.clone();
                for &(_, value) in &self.model.fields[fields.start as usize..fields.end as usize] {
                    self.value(value);
                }
            }
            Rvalue::Call { callee, args, .. } => {
                self.value(callee);
                for &value in self.model.call_operands(args) {
                    self.value(value);
                }
            }
            Rvalue::DivideWide(values) => {
                for value in values {
                    self.value(value);
                }
            }
            Rvalue::ScalarAssembly(_, values) => {
                for value in values.into_iter().flatten() {
                    self.value(value);
                }
            }
            Rvalue::FloatAssembly(_, values) | Rvalue::MaskedAssembly(_, values) => {
                for value in values.into_iter().flatten() {
                    self.value(value);
                }
            }
            Rvalue::InlineAssembly(template, first) => {
                let template = &self.typed.inline_assembly.as_ref().unwrap()[template as usize];
                let count = usize::from(template.inputs);
                for &value in &self.model.arguments[first as usize..first as usize + count] {
                    self.value(value);
                }
            }
            Rvalue::MemoryAssembly(op, first) => {
                let count = op.operands().len();
                for &value in &self.model.arguments[first as usize..first as usize + count] {
                    self.value(value);
                }
            }
            _ => {}
        }
    }
}
