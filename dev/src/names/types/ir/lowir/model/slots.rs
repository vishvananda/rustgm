// Keep the frame bounded for functions that construct a large result in
// many mutually exclusive arms. A slot is eligible only when every access
// is visible here. No field or padding byte has to be known initialized.
use std::cmp::Reverse;
use std::collections::BinaryHeap;

use super::{
    Builder, Callee, End, Function, Inst, Memory, ObjectCopy, Operand, OperandKind, Slot, Ty,
};

// A recursive visitor can exhaust a 2 MiB thread stack after just
// a few dozen calls even when each branch constructs a modest record.
const LARGE_FRAME: u64 = 32 * 1024;

impl Builder {
    pub(in crate::names::types::ir::lowir) fn finish_procedure(
        mut self,
        compact: bool,
    ) -> Function {
        if compact {
            self.share_large_objects();
            if self.mode == super::CodegenMode::Hosted {
                self.coalesce_blocks();
                self.body.forward_slot_copies();
            }
        }
        self.body
    }

    // The CFG places normal continuations next to calls and drop sequences.
    // Once a cleanup region has gone away, a sole jump into that continuation
    // need not divide the native instructions into two blocks. Include EH
    // labels even though those edges are not block terminators.
    fn coalesce_blocks(&mut self) {
        let body = &mut self.body;
        if body.blocks.len() < 2 {
            return;
        }
        let mut entries = vec![0u8; self.next_block];
        let mut mark = |target: super::BlockId| {
            let count = &mut entries[target.index()];
            *count = count.saturating_add(1);
        };
        for block in &body.blocks {
            match block.terminator {
                End::Jump(to) => mark(to),
                End::Branch(_, yes, no) => {
                    mark(yes);
                    mark(no);
                }
                End::Return(_) | End::Unreachable => {}
            }
        }
        for inst in &body.insts {
            if let Inst::EhCleanup(to) | Inst::EhTry(to) = *inst {
                mark(to);
            }
        }
        body.blocks.dedup_by(|next, prior| {
            if entries[next.id.index()] == 1
                && matches!(prior.terminator, End::Jump(to) if to == next.id)
            {
                prior.end = next.end;
                std::mem::swap(&mut prior.terminator, &mut next.terminator);
                true
            } else {
                false
            }
        });
    }

    fn share_large_objects(&mut self) {
        let body = &mut self.body;
        if body.objects.len() < 16
            || body.target.is_some()
            || body
                .objects
                .iter()
                .fold(0u64, |size, layout| size.saturating_add(layout.0))
                < LARGE_FRAME
        {
            return;
        }
        let mut access = Accesses::new(body, self.next_temp);
        if access.collect(body, self.next_block) {
            body.merge_objects(&access.aliases(body));
        }
    }
}

#[derive(Clone, Copy)]
enum Address {
    None,
    Ordinary(Slot),
    Indirect(Slot),
}

struct Lifetime {
    first: usize,
    last: usize,
    escaped: bool,
}

struct Accesses {
    addresses: Vec<Address>,
    lifetimes: Vec<Lifetime>,
    point: usize,
}

impl Accesses {
    fn new(body: &Function, count: u32) -> Self {
        let mut uses = Self {
            addresses: vec![Address::None; count as usize],
            lifetimes: (0..body.slots.len())
                .map(|_| Lifetime {
                    first: usize::MAX,
                    last: 0,
                    escaped: false,
                })
                .collect(),
            point: 0,
        };
        // Address temporaries and their byte offsets are built in
        // definition order even when a handler precedes its landing pad.
        for inst in &body.insts {
            let (dst, address) = match *inst {
                Inst::SlotAddr(dst, slot) => (dst, Address::Ordinary(slot)),
                Inst::IndirectAddr(dst, slot) => (dst, Address::Indirect(slot)),
                Inst::Index(dst, _, base, _) => (
                    dst,
                    uses.origin(base).map_or(Address::None, Address::Ordinary),
                ),
                _ => continue,
            };
            let OperandKind::Temporary(index) = dst.kind() else {
                unreachable!()
            };
            uses.addresses[index as usize] = address;
        }
        uses
    }

    fn origin(&self, address: Operand) -> Option<Slot> {
        let index = match address.kind() {
            OperandKind::Temporary(index) => index,
            OperandKind::Slot(index) => {
                return Some(Slot::stack(index as usize));
            }
            _ => return None,
        };
        match self.addresses[index as usize] {
            Address::None => None,
            Address::Ordinary(slot) | Address::Indirect(slot) => Some(slot),
        }
    }

    fn use_memory(&mut self, memory: Memory) {
        let slot = match memory {
            Memory::Slot(slot) => Some(slot),
            Memory::Pointer(address) => self.origin(address),
            Memory::Global(_) => None,
        };
        if let Some(slot) = slot {
            let life = &mut self.lifetimes[slot.index() as usize];
            life.first = life.first.min(self.point);
            life.last = life.last.max(self.point);
        }
    }

    fn escape(&mut self, value: Operand) {
        if let Some(slot) = self.origin(value) {
            self.lifetimes[slot.index() as usize].escaped = true;
        }
    }

    fn call(&mut self, body: &Function, index: usize) -> bool {
        let call = &body.calls[index];
        if let Callee::Indirect(callee) = call.callee {
            self.escape(callee);
        }
        let end = body
            .calls
            .get(index + 1)
            .map_or(body.args.len(), |next| next.args as usize);
        for &operand in &body.args[call.args as usize..end] {
            match operand.kind() {
                OperandKind::Slot(_) => return false,
                OperandKind::Temporary(i)
                    if matches!(self.addresses[i as usize], Address::Indirect(_)) =>
                {
                    self.use_memory(Memory::Pointer(operand));
                }
                _ => self.escape(operand),
            }
        }
        true
    }

    fn collect(&mut self, body: &Function, block_count: usize) -> bool {
        let Some(points) = body.block_points(block_count) else {
            return false;
        };
        for (index, &point) in points.iter().enumerate() {
            self.point = point;
            for inst in body.instructions(index) {
                match *inst {
                    Inst::SlotAddr(_, slot) | Inst::IndirectAddr(_, slot) => {
                        self.use_memory(Memory::Slot(slot));
                    }
                    Inst::Load(_, _, memory) => self.use_memory(memory),
                    Inst::Store(_, value, memory) => {
                        self.use_memory(memory);
                        self.escape(value);
                    }
                    Inst::Index(_, _, base, offset) => {
                        self.use_memory(Memory::Pointer(base));
                        self.escape(offset);
                    }
                    Inst::CopyObj(id) => {
                        let copy = &body.copies[id as usize];
                        self.use_memory(Memory::Pointer(copy.source));
                        self.use_memory(Memory::Pointer(copy.target));
                    }
                    Inst::NonNull(_, v)
                    | Inst::Copy(_, _, v)
                    | Inst::Unary(_, _, _, v)
                    | Inst::Convert(_, _, _, _, v) => self.escape(v),
                    Inst::Binary(_, _, _, a, b) | Inst::Cmp(_, _, _, a, b) => {
                        self.escape(a);
                        self.escape(b);
                    }
                    Inst::Call(_, id) => {
                        if !self.call(body, id as usize) {
                            return false;
                        }
                    }
                    Inst::GlobalAddr(..)
                    | Inst::VtableAddr(..)
                    | Inst::Addr(..)
                    | Inst::EhEnd
                    | Inst::EhCatchAll(_)
                    | Inst::Exception(_)
                    | Inst::EhTry(_)
                    | Inst::EhCleanup(_) => {}
                    _ => return false,
                }
            }
            match body.blocks[index].terminator {
                End::Return(Some(value)) => {
                    if matches!(value.kind(), OperandKind::Slot(_)) {
                        return false;
                    }
                    self.escape(value);
                }
                End::Branch(value, _, _) => self.escape(value),
                _ => {}
            }
        }
        true
    }

    fn aliases(&self, body: &Function) -> Vec<usize> {
        let mut choices = Vec::new();
        let mut objects = body.objects.iter();
        for (index, ty) in body.slots.iter().enumerate() {
            if *ty == Ty::Object {
                let Some(&layout) = objects.next() else {
                    unreachable!()
                };
                let life = &self.lifetimes[index];
                if !life.escaped && life.first <= life.last {
                    choices.push((layout, life.first, life.last, index));
                }
            }
        }
        choices.sort_unstable();
        // Allocate each exact layout separately. Retire a slot only
        // strictly after its last use, including both ends of a copy.
        let mut aliases: Vec<_> = (0..body.slots.len()).collect();
        let mut pool = BinaryHeap::new();
        let mut previous = None;
        for (layout, first, last, index) in choices {
            if previous != Some(layout) {
                pool.clear();
                previous = Some(layout);
            }
            if let Some(&Reverse((end, existing))) = pool.peek()
                && end < first
            {
                pool.pop();
                aliases[index] = existing;
            }
            pool.push(Reverse((last, aliases[index])));
        }
        aliases
    }
}

#[derive(Clone, Copy, Default)]
struct SlotAccess {
    exposed: bool,
    indirect: bool,
    transfers: u8,
}

impl SlotAccess {
    fn addressed(self) -> bool {
        self.exposed || self.indirect
    }
}

impl ObjectCopy {
    // Copying via a private temporary is a valid way to move overlapping
    // bytes. Bypass it only if the remaining copy cannot overlap.
    fn bypass(&mut self, next: &Self, uses: &[SlotAccess]) -> bool {
        let OperandKind::Slot(index) = self.target.kind() else {
            return false;
        };
        let middle = uses[index as usize];
        if middle.addressed()
            || middle.transfers != 2
            || self.target != next.source
            || self.size != next.size
            || self.source == next.target
        {
            return false;
        }
        let disjoint = match (self.source.kind(), next.target.kind()) {
            (OperandKind::Slot(_), OperandKind::Slot(_)) => true,
            (OperandKind::Slot(slot), _) | (_, OperandKind::Slot(slot)) => {
                // For a weakly aligned access through a pointer, preserve
                // the snapshot boundary. Joining it to a packed field
                // can make the consumer split and reassemble every byte.
                !uses[slot as usize].exposed
                    && self.size.min(8) <= u64::from(self.align.min(next.align))
            }
            _ => false,
        };
        if disjoint {
            self.target = next.target;
            self.align = self.align.min(next.align);
        }
        disjoint
    }
}

impl Function {
    fn instructions(&self, index: usize) -> &[Inst] {
        let first = if index == 0 {
            0
        } else {
            self.blocks[index - 1].end as usize
        };
        &self.insts[first..self.blocks[index].end as usize]
    }

    fn block_points(&self, block_count: usize) -> Option<Vec<usize>> {
        let count = self.blocks.len();
        let mut indices = vec![0; block_count];
        let mut starts = vec![0];
        let mut edges = Vec::new();
        let mut leaves_scope = vec![false; count];
        let mut carries_scope = vec![false; count];
        let mut pending = Vec::new();
        for (i, block) in self.blocks.iter().enumerate() {
            indices[block.id.index()] = i;
            let mut scopes = 0usize;
            let mut handler = 0;
            for inst in self.instructions(i) {
                match inst {
                    Inst::EhTry(target) | Inst::EhCleanup(target) => {
                        edges.push(target.index());
                        if scopes == 0 {
                            handler = target.index();
                        }
                        scopes += 1;
                    }
                    Inst::EhEnd if scopes == 0 => leaves_scope[i] = true,
                    Inst::EhEnd => scopes -= 1,
                    _ => {}
                }
            }
            if scopes > 1 {
                return None;
            }
            if scopes == 1 {
                carries_scope[i] = true;
                pending.push((i, handler));
            }
            match block.terminator {
                End::Jump(target) => edges.push(target.index()),
                End::Branch(_, a, b) => edges.extend([a.index(), b.index()]),
                _ => {}
            }
            starts.push(edges.len());
        }
        // A guard can split a protected call across blocks. Include the
        // landing pad at every normal successor up to the matching end.
        // Keep distinct or nested open scopes conservative.
        let mut inherited = vec![None; count];
        while let Some((from, handler)) = pending.pop() {
            let next = match self.blocks[from].terminator {
                End::Jump(next) => [Some(next), None],
                End::Branch(_, yes, no) => [Some(yes), Some(no)],
                _ => continue,
            };
            for target in next.into_iter().flatten() {
                let child = indices[target.index()];
                if let Some(previous) = inherited[child] {
                    if previous != handler {
                        return None;
                    }
                    continue;
                }
                inherited[child] = Some(handler);
                if !leaves_scope[child] {
                    if carries_scope[child] {
                        return None;
                    }
                    pending.push((child, handler));
                }
            }
        }
        let successors = |i: usize| {
            edges[starts[i]..starts[i + 1]]
                .iter()
                .chain(&inherited[i])
                .map(|&id| indices[id])
        };
        let mut seen = vec![false; count];
        let mut order = Vec::with_capacity(count);
        let mut todo = Vec::new();
        for i in 0..count {
            todo.push((i, false));
            while let Some((node, finished)) = todo.pop() {
                if finished {
                    order.push(node);
                } else if !std::mem::replace(&mut seen[node], true) {
                    todo.push((node, true));
                    todo.extend(successors(node).map(|child| (child, false)));
                }
            }
        }
        order.reverse();
        // Reverse postorder keeps most edges forward. Collapse each
        // backward span, including exceptional control flow and overlaps.
        // The resulting point never decreases along any execution path.
        let mut points = vec![0; count];
        for (position, &node) in order.iter().enumerate() {
            points[node] = position;
        }
        let mut through = (0..count).collect::<Vec<_>>();
        for (position, &node) in order.iter().enumerate() {
            for succ in successors(node) {
                let end = &mut through[points[succ]];
                *end = (*end).max(position);
            }
        }
        let mut first = 0;
        let mut last = 0;
        for (index, (&end, node)) in through.iter().zip(order).enumerate() {
            if index > last {
                first = index;
            }
            last = last.max(end);
            points[node] = first;
        }
        Some(points)
    }

    // A full transfer can go straight to the final destination when no
    // instruction or jump separates the copies. Preserve block boundaries
    // even for empty blocks and do not move a read across a side effect.
    fn bypass_private_copies(&mut self, uses: &[SlotAccess]) {
        let mut blocks = self.blocks.iter_mut().peekable();
        let mut at = 0;
        let mut kept = 0;
        let mut prior: Option<usize> = None;
        self.insts.retain(|inst| {
            while let Some(block) = blocks.next_if(|block| block.end == at) {
                block.end = kept;
                prior = None;
            }
            at += 1;
            if let Inst::CopyObj(index) = *inst {
                let (earlier, tail) = self.copies.split_at_mut(index as usize);
                if let Some(first) = prior
                    && earlier[first].bypass(&tail[0], uses)
                {
                    return false;
                }
                prior = Some(index as usize);
            } else {
                prior = None;
            }
            kept += 1;
            true
        });
        for block in blocks {
            block.end = kept;
        }
    }

    // In a chain of by-value transfers an exact word is often already
    // available from an earlier store. Never load an aggregate as an
    // integer to discover that word. Padding need not be initialized.
    fn forward_slot_copies(&mut self) {
        if self.copies.is_empty() {
            return;
        }
        // Only trust observations of slots that cannot be written through
        // an alias. A direct call argument can name an object without an
        // explicit instruction taking its address.
        let mut uses = vec![SlotAccess::default(); self.slots.len()];
        for arg in &self.args {
            if let OperandKind::Slot(index) = arg.kind() {
                uses[index as usize].exposed = true;
            }
        }
        for block in &self.blocks {
            if let End::Return(Some(value)) = block.terminator
                && let OperandKind::Slot(index) = value.kind()
            {
                uses[index as usize].exposed = true;
            }
        }
        let mut adjacent = false;
        let mut copying = false;
        for inst in &self.insts {
            match *inst {
                Inst::SlotAddr(_, slot) => uses[slot.index() as usize].exposed = true,
                // An indirect Rust call can modify its private transfer slot,
                // but the address lives only for that call, as in frame sharing.
                Inst::IndirectAddr(_, slot) => uses[slot.index() as usize].indirect = true,
                Inst::Load(_, _, Memory::Slot(slot)) | Inst::Store(_, _, Memory::Slot(slot)) => {
                    uses[slot.index() as usize].transfers = u8::MAX;
                }
                Inst::CopyObj(index) => {
                    let copy = &self.copies[index as usize];
                    for address in [copy.source, copy.target] {
                        if let OperandKind::Slot(slot) = address.kind() {
                            let count = &mut uses[slot as usize].transfers;
                            *count = count.saturating_add(1);
                        }
                    }
                    adjacent |= copying;
                }
                _ => {}
            }
            copying = matches!(*inst, Inst::CopyObj(_));
        }
        if adjacent {
            self.bypass_private_copies(&uses);
        }
        let mut stores = vec![None; self.slots.len()];
        let mut start = 0;
        for block in &self.blocks {
            let end = block.end as usize;
            for inst in &mut self.insts[start..end] {
                match *inst {
                    Inst::Store(ty, value, Memory::Slot(slot)) => {
                        stores[slot.index() as usize] = Some((block.id, ty, value));
                    }
                    Inst::CopyObj(index) => {
                        let copy = &self.copies[index as usize];
                        let OperandKind::Slot(dst) = copy.target.kind() else {
                            continue;
                        };
                        let dst = dst as usize;
                        stores[dst] = if let OperandKind::Slot(src) = copy.source.kind()
                            && !uses[src as usize].addressed()
                            && let Some((at, ty, value)) = stores[src as usize]
                            && at == block.id
                            && self.slots[dst] == Ty::Object
                            && !ty.is_float()
                            && ty != Ty::V128
                            && copy.size != 0
                            && copy.size == u64::from(ty.width() / 8)
                            && copy.size.min(8) <= u64::from(copy.align)
                        {
                            let slot = Slot::stack(dst);
                            *inst = Inst::Store(ty, value, Memory::Slot(slot));
                            Some((at, ty, value))
                        } else {
                            None
                        };
                    }
                    _ => {}
                }
            }
            start = end;
        }
    }

    fn merge_objects(&mut self, aliases: &[usize]) {
        let mut index = 0;
        let mut source = 0;
        let mut object = 0;
        let mut output = 0;
        let mut numbers = vec![0; aliases.len()];
        self.slots.retain(|ty| {
            let keep = aliases[index] == index;
            if *ty == Ty::Object {
                if keep {
                    self.objects[object] = self.objects[source];
                    object += 1;
                }
                source += 1;
            }
            if keep {
                numbers[index] = output;
                output += 1;
            }
            index += 1;
            keep
        });
        self.objects.truncate(object);
        let renamed = |index: u32| Slot::stack(numbers[aliases[index as usize]]);
        for copy in &mut self.copies {
            for address in [&mut copy.source, &mut copy.target] {
                if let OperandKind::Slot(index) = address.kind() {
                    *address = Operand::slot(renamed(index));
                }
            }
        }
        for inst in &mut self.insts {
            if let Inst::SlotAddr(_, slot)
            | Inst::IndirectAddr(_, slot)
            | Inst::Load(_, _, Memory::Slot(slot))
            | Inst::Store(_, _, Memory::Slot(slot)) = inst
            {
                *slot = renamed(slot.index());
            }
        }
    }
}

#[cfg(test)]
#[test]
fn bulk_copies_follow_reused_storage() {
    // Both ends of a copy must be alive, but a straight-line sequence
    // of independent transfers should not require a growing frame.
    let mut build = Builder::new(1);
    build.mode = super::CodegenMode::Hosted;
    let input = Memory::Pointer(Operand::parameter(0));
    let output = Memory::Pointer(Operand::parameter(1));
    for _ in 0..16 {
        let first = Memory::Slot(build.object(4096, 8));
        let second = Memory::Slot(build.object(4096, 8));
        build.copy_object(4096, 8, input, first);
        build.copy_object(4096, 8, first, second);
        build.copy_object(4096, 8, second, output);
        let next = build.allocate_block();
        build.end(End::Jump(next));
        build.current = next;
    }
    build.end(End::Return(None));
    let body = build.finish_procedure(true);
    assert!(body.objects.len() <= 2);
    let (transfers, remainder) = body.copies.as_chunks::<3>();
    assert!(!transfers.is_empty() && remainder.is_empty());
    for [input, copy, output] in transfers {
        let (first, second) = (copy.source, copy.target);
        assert_eq!(input.target, first);
        assert_eq!(output.source, second);
        assert_ne!(first, second);
        for address in [first, second] {
            assert!(
                matches!(address.kind(), OperandKind::Slot(i) if (i as usize) < body.slots.len())
            );
        }
    }
}
