use super::super::{
    Model,
    destruction::{Kind, PartialStep, RecipeId},
};
use super::model::{Binary, Cmp};
use super::{
    Address, BlockId, Body, Builder, Callee, End, Instruction, IntType, Lower, Memory, Operand,
    Place, Procedure, SignatureId, Symbol, Ty, TypeId,
};
use crate::names::types::ir::lowir::LowerResult;
use crate::source::Missing;

#[derive(Clone, Copy)]
enum Tag {
    Known(u32),
    Nullable(Operand, Ty, crate::names::types::layout::Nullable),
    Integer(Operand, Ty, IntType),
}

impl Lower<'_> {
    // Storage can go live immediately before a complete value initializes
    // all its parts. No other flag write can observe the initial clear.
    // Look only within a short run of these markers in the same block.
    pub(super) fn flag_overwritten(rest: &[super::super::Statement], index: u32) -> bool {
        for statement in rest.iter().take(8) {
            match statement.kind {
                Instruction::DropFlag(other, _) if other == index => return true,
                // The value has already been evaluated. Only the write
                // to the local remains. It neither reads a flag nor unwinds.
                Instruction::DropFlag(..)
                | Instruction::Live(_)
                | Instruction::Store(Place::Local(_), _) => {}
                _ => break,
            }
        }
        false
    }

    pub(super) fn prepare_drop_flags(
        &mut self,
        body: &Body,
        build: &mut Builder,
        frame_flags: u32,
    ) {
        self.drop_flags.clear();
        self.frame_drop_flags = None;
        let Some(&flags) = self.source.model.destruction.flags.get(&body.def) else {
            return;
        };
        let zero = build.int(0);
        for _ in frame_flags..flags {
            let slot = build.slot(Ty::U8);
            build.store(Ty::U8, zero, slot);
            self.drop_flags.push(slot);
        }
    }

    pub(super) fn drop_flag(&self, build: &mut Builder, index: u32) -> Memory {
        let mut stack = index;
        if let Some((base, count)) = self.frame_drop_flags {
            if index < count {
                return base.offset(build, u64::from(index)).memory;
            }
            stack -= count;
        }
        Memory::Slot(self.drop_flags[stack as usize])
    }

    pub(super) fn record_drop_backing(&mut self, body: &Body, order: &[BlockId]) {
        if !body.has(Body::DESTRUCTION) {
            return;
        }
        let model = &self.source.model;
        for &id in order {
            for statement in model.statements(&model.blocks(body)[id.index()]) {
                let place = match statement.kind {
                    Instruction::Destroy(index) => {
                        model.destruction.operations[index as usize].place
                    }
                    Instruction::DestroyParts(index) => {
                        model.destruction.partials[index as usize].place
                    }
                    _ => continue,
                };
                if let Some(Place::Local(local)) = model.place_root(body, place)
                    && self.ty(model.locals(body)[local.index()].ty).0 == Ty::Void
                {
                    self.zero_locals.resize(model.locals(body).len(), false);
                    self.zero_locals[local.index()] = true;
                }
            }
        }
    }

    pub(super) fn destroy(
        &mut self,
        body: &Body,
        index: u32,
        build: &mut Builder,
    ) -> LowerResult<()> {
        let Model { destruction, .. } = &self.source.model;
        let operation = destruction.operations[index as usize];
        let next = self.begin_drop_if(build, operation.flag);
        let address = self.require_address(body, operation.place, build)?;
        self.call_drop(build, operation.recipe, address)?;
        Self::end_drop_if(build, next);
        Ok(())
    }

    fn begin_drop_if(
        &self,
        build: &mut Builder,
        flag: Option<std::num::NonZeroU32>,
    ) -> Option<BlockId> {
        flag.map(|flag| {
            let memory = self.drop_flag(build, flag.get() - 1);
            let value = build.load_memory(Ty::U8, memory);
            let active = build.allocate_block();
            let next = build.allocate_block();
            build.end(End::Branch(value, active, next));
            build.current = active;
            next
        })
    }

    fn end_drop_if(build: &mut Builder, next: Option<BlockId>) {
        if let Some(next) = next {
            build.end(End::Jump(next));
            build.current = next;
        }
    }

    pub(super) fn destroy_parts(
        &mut self,
        body: &Body,
        index: u32,
        build: &mut Builder,
    ) -> LowerResult<()> {
        let plan = self.source.model.destruction.partials[index as usize];
        let address = self.require_address(body, plan.place, build)?;
        self.drop_parts(
            build,
            address,
            &self.source.model.destruction.steps,
            plan.start,
            plan.end,
            false,
        )?;
        Ok(())
    }

    pub(super) fn drop_parts(
        &mut self,
        build: &mut Builder,
        root: Address,
        steps: &[PartialStep],
        mut start: u32,
        end: u32,
        variant: bool,
    ) -> LowerResult<()> {
        while start < end {
            let step = steps[start as usize];
            start += 1;
            match step {
                PartialStep::Field(offset, recipe, flag) => {
                    let address = variant.then(|| root.offset(build, offset));
                    let next = self.begin_drop_if(build, flag);
                    let address = address.unwrap_or_else(|| root.offset(build, offset));
                    if let Some(recipe) = recipe {
                        self.call_drop(build, recipe, address)?;
                    }
                    Self::end_drop_if(build, next);
                }
                PartialStep::Interval(offset, first, last, recipe, flag) => {
                    let next = self.begin_drop_if(build, flag);
                    let address = root.offset(build, offset);
                    let end = build.int(last.into());
                    self.drop_interval(build, address, recipe, first, end)?;
                    Self::end_drop_if(build, next);
                }
                PartialStep::Switch(offset, ty, flag, limit) => {
                    let next = self.begin_drop_if(build, flag);
                    let address = root.offset(build, offset);
                    self.drop_partial_variants(build, root, address, ty, steps, (start, limit))?;
                    Self::end_drop_if(build, next);
                    start = limit;
                }
                PartialStep::Variant(..) => unreachable!("variant outside its tag test"),
                PartialStep::OwnedBox {
                    offset,
                    owner,
                    shell,
                    flag,
                    end: limit,
                } => {
                    let next = self.begin_drop_if(build, flag);
                    let boxed = root.offset(build, offset);
                    if start < limit {
                        let (field, payload) = self
                            .source
                            .aggregates
                            .box_storage(&self.source.types, owner)
                            .ok_or(Missing("box storage field"))?;
                        let address = self.box_payload(boxed, owner, field, payload, build);
                        self.drop_parts(build, address, steps, start, limit, false)?;
                    }
                    if let Some(shell) = shell {
                        self.call_drop(build, shell, boxed)?;
                    }
                    Self::end_drop_if(build, next);
                    start = limit;
                }
            }
        }
        Ok(())
    }

    fn drop_partial_variants(
        &mut self,
        build: &mut Builder,
        root: Address,
        address: Address,
        ty: TypeId,
        steps: &[PartialStep],
        (mut start, stop): (u32, u32),
    ) -> LowerResult<()> {
        let Some(tag) = self.load_drop_tag(build, address, ty) else {
            while start < stop {
                let PartialStep::Variant(_, end) = steps[start as usize] else {
                    unreachable!()
                };
                self.drop_parts(build, root, steps, start + 1, end, true)?;
                start = end;
            }
            return Ok(());
        };
        let exit = build.allocate_block();
        while start < stop {
            let PartialStep::Variant(variant, end) = steps[start as usize] else {
                unreachable!()
            };
            let test = self.drop_tag_matches(build, tag, variant);
            let yes = build.allocate_block();
            let no = build.allocate_block();
            build.end(End::Branch(test, yes, no));
            build.current = yes;
            self.drop_parts(build, root, steps, start + 1, end, true)?;
            build.end(End::Jump(exit));
            build.current = no;
            start = end;
        }
        build.end(End::Jump(exit));
        build.current = exit;
        Ok(())
    }

    pub(super) fn drop_signature(&mut self) -> LowerResult<SignatureId> {
        if let Some(id) = self.drop_signature {
            return Ok(id);
        }
        let id = self.program.signature([Ty::Ptr], Ty::Void, false)?;
        self.drop_signature = Some(id);
        Ok(id)
    }

    fn dynamic_drop_signature(&mut self, metadata: Ty) -> LowerResult<SignatureId> {
        let signature = &mut self.dynamic_drop_signatures[usize::from(metadata == Ty::Ptr)];
        if let Some(id) = *signature {
            return Ok(id);
        }
        let id = self
            .program
            .signature([Ty::Ptr, metadata], Ty::Void, false)?;
        *signature = Some(id);
        Ok(id)
    }

    pub(super) fn call_drop(
        &mut self,
        build: &mut Builder,
        recipe: RecipeId,
        mut address: Address,
    ) -> LowerResult<()> {
        let plan = self.source.recipes.get(recipe);
        if let Some(ty) = self.drop_metadata(&plan.kind) {
            self.demand_drop(recipe);
            let pointer = build.memory_address(address.memory);
            let metadata = address
                .metadata
                .ok_or(Missing("unsized destruction metadata"))?;
            let signature = self.dynamic_drop_signature(ty)?;
            self.drop_call(
                build,
                Callee::Direct(Symbol::Drop(recipe)),
                signature,
                [pointer, metadata],
            )?;
            return Ok(());
        }
        let layout = plan.layout;
        if address.align < layout.align() {
            let slot = build.object(layout.size.max(u64::from(layout.align())), layout.align());
            if layout.size != 0 {
                build.copy_object(
                    layout.size,
                    address.align,
                    address.memory,
                    Memory::Slot(slot),
                );
            }
            address = Address::slot(slot, layout.align());
        }
        self.demand_drop(recipe);
        let pointer = build.memory_address(address.memory);
        let signature = self.drop_signature()?;
        self.drop_call(
            build,
            Callee::Direct(Symbol::Drop(recipe)),
            signature,
            [pointer],
        )?;
        Ok(())
    }

    pub(super) fn demand_drop(&mut self, recipe: RecipeId) {
        if self.demanded_recipes.insert(recipe) {
            self.demand(Symbol::Drop(recipe));
        }
    }

    pub(super) fn drop_glue_procedure(
        &mut self,
        symbol: Symbol,
        signature: TypeId,
        recipe: Option<RecipeId>,
    ) -> LowerResult<Procedure> {
        let signature = self.call_signature(signature, false)?;
        let mut build = Builder::new(1);
        if let Some(recipe) = recipe {
            let plan = self.source.recipes.get(recipe);
            let input = Operand::parameter(0);
            let (pointer, metadata) = if let Some(metadata) = self.drop_metadata(&plan.kind) {
                if self
                    .program
                    .params(&self.program.signatures[signature.index()])[0]
                    == Ty::I128
                {
                    let slot = build.object(16, 8);
                    build.store(Ty::I128, input, slot);
                    let pointer = build.load(Ty::Ptr, slot);
                    let address = Address::slot(slot, 8).offset(&mut build, 8);
                    (pointer, Some(build.load_memory(metadata, address.memory)))
                } else {
                    let pair = Address {
                        memory: Memory::Pointer(input),
                        align: 8,
                        metadata: None,
                    };
                    let pointer = build.load_memory(Ty::Ptr, pair.memory);
                    let address = pair.offset(&mut build, 8);
                    (pointer, Some(build.load_memory(metadata, address.memory)))
                }
            } else {
                (input, None)
            };
            let address = Address {
                memory: Memory::Pointer(pointer),
                align: plan.layout.align(),
                metadata,
            };
            self.call_drop(&mut build, recipe, address)?;
        }
        build.end(End::Return(None));
        Ok(Procedure {
            symbol,
            signature,
            body: Some(build.body),
        })
    }

    pub(super) fn drop_procedure(&mut self, id: RecipeId) -> LowerResult<Procedure> {
        let recipe = self.source.recipes.get(id);
        let metadata = self.drop_metadata(&recipe.kind);
        let signature = match metadata {
            Some(metadata) => self.dynamic_drop_signature(metadata)?,
            None => self.drop_signature()?,
        };
        let mut build = Builder::new(1);
        let pointer = Operand::parameter(0);
        let address = Address {
            memory: Memory::Pointer(pointer),
            align: recipe.layout.align(),
            metadata: metadata.map(|_| Operand::parameter(1)),
        };
        if self.unwind
            && (recipe.method.is_some()
                && !matches!(&recipe.kind, Kind::Product(fields, _) if fields.is_empty())
                || matches!(&recipe.kind, Kind::Product(fields, _) if fields.len() > 1)
                || matches!(&recipe.kind, Kind::Future(frame, states)
                    if self.source.recipes.frame_parts(*frame).is_some()
                        || self.source.recipes.variants(states.clone()).iter().any(|(_, fields)| fields.len() > 1))
                || matches!(&recipe.kind, Kind::Sum(_, variants)
                    if self.source.recipes.variants(variants.clone()).iter().any(|(_, fields)| fields.len() > 1))
                || matches!(
                    &recipe.kind,
                    Kind::Array(_, 2..) | Kind::Slice(Some(_)) | Kind::OwnedBox(..)
                ))
        {
            build.begin_drop_sequence(true);
        }
        self.drop_method(&mut build, id, pointer, address.metadata)?;
        self.drop_contents(&mut build, &recipe.kind, address)?;
        if let Some((exception, pending)) = build.end_drop_sequence()? {
            let resume = build.allocate_block();
            let done = build.allocate_block();
            build.end(End::Branch(pending, resume, done));
            build.current = resume;
            self.resume_unwind(&mut build, exception)?;
            build.end(End::Unreachable);
            self.finish_drop_handlers(&mut build, true)?;
            build.current = done;
        }
        build.end(End::Return(None));
        Ok(Procedure {
            symbol: Symbol::Drop(id),
            signature,
            body: Some(build.body),
        })
    }

    pub(super) fn drop_method(
        &mut self,
        build: &mut Builder,
        recipe: RecipeId,
        pointer: Operand,
        metadata: Option<Operand>,
    ) -> LowerResult<()> {
        let recipe = self.source.recipes.get(recipe);
        if let Some(mut method) = recipe.method {
            if let Some(owner) = recipe.method_type {
                method = self.source.drop_methods[&(method, owner)];
            }
            // Glue splits a wide pointer into its address and metadata.
            // A user's Drop method instead takes an ordinary &mut Self.
            let (pointer, signature) = if let Some(ty) = self.drop_metadata(&recipe.kind) {
                let value = metadata.ok_or(Missing("wide destructor receiver metadata"))?;
                let slot = build.object(16, 8);
                super::references::store_wide_with(slot, pointer, value, ty, build);
                if self.program.hosted() {
                    (
                        build.load(Ty::I128, slot),
                        self.program.signature([Ty::I128], Ty::Void, false)?,
                    )
                } else {
                    (
                        build.memory_address(Memory::Slot(slot)),
                        self.drop_signature()?,
                    )
                }
            } else {
                (pointer, self.drop_signature()?)
            };
            let method = self.addressable_callable(method)?;
            self.drop_call(
                build,
                Callee::Direct(Symbol::Rust(method)),
                signature,
                [pointer],
            )?;
        }
        Ok(())
    }

    pub(super) fn drop_contents(
        &mut self,
        build: &mut Builder,
        kind: &Kind,
        address: Address,
    ) -> LowerResult<()> {
        match kind {
            Kind::Deferred(_) | Kind::Slice(None) => {}
            Kind::Future(ty, states) => self.drop_future(build, address, *ty, states.clone())?,
            Kind::Product(fields, Some(tail))
                if self.object_storage_tail(*tail).is_some()
                    && self.source.types.storage_needs_drop(*tail) =>
            {
                // The erased field starts after the prefix rounded up to
                // the alignment in the concrete object's vtable.
                let last = fields
                    .clone()
                    .next_back()
                    .ok_or(Missing("dynamic tail drop field"))?;
                self.drop_fields(build, address, fields.start..last)?;
                let step = self.source.recipes.steps(last..fields.end)[0];
                let field = self.dynamic_tail_address(address, *tail, step.offset, build)?;
                self.call_drop(build, step.recipe, field)?;
            }
            Kind::Product(fields, _) => self.drop_fields(build, address, fields.clone())?,
            Kind::Sum(ty, variants) => self.drop_variants(build, address, *ty, variants.clone())?,
            &Kind::Array(element, 1) => self.call_drop(build, element, address)?,
            &Kind::Array(element, length) => {
                let end = build.int(length.into());
                self.drop_interval(build, address, element, 0, end)?;
            }
            &Kind::Slice(Some(element)) => {
                self.drop_interval(
                    build,
                    address,
                    element,
                    0,
                    address.metadata.ok_or(Missing("wide pointer metadata"))?,
                )?;
            }
            Kind::Object => self.drop_object(build, address)?,
            &Kind::OwnedBox(owner, shell, payload) => {
                let (field, target) = self
                    .source
                    .aggregates
                    .box_storage(&self.source.types, owner)
                    .ok_or(Missing("box storage field"))?;
                let pointee = self.box_payload(address, owner, field, target, build);
                self.call_drop(build, payload.ok_or(Missing("boxed payload"))?, pointee)?;
                self.call_drop(build, shell, address)?;
            }
        }
        Ok(())
    }

    pub(super) fn initialized_variant(
        &self,
        build: &mut Builder,
        address: Address,
        ty: TypeId,
        variant: u32,
    ) -> Operand {
        match self.load_drop_tag(build, address, ty) {
            Some(tag) => self.drop_tag_matches(build, tag, variant),
            None => build.int(1),
        }
    }

    fn drop_object(&mut self, build: &mut Builder, address: Address) -> LowerResult<()> {
        let table = address.metadata.ok_or(Missing("wide pointer metadata"))?;
        let method = build.load_memory(Ty::Ptr, Memory::Pointer(table));
        let null = build.int(0);
        let present = build.cmp(Cmp::Ne, Ty::Ptr, method, null);
        let call = build.allocate_block();
        let exit = build.allocate_block();
        build.end(End::Branch(present, call, exit));
        build.current = call;
        let operand = build.memory_address(address.memory);
        build.call(
            Callee::Indirect(method),
            self.drop_signature()?,
            Ty::Void,
            [operand],
        );
        build.end(End::Jump(exit));
        build.current = exit;
        Ok(())
    }

    pub(super) fn drop_fields(
        &mut self,
        build: &mut Builder,
        address: Address,
        fields: std::ops::Range<u32>,
    ) -> LowerResult<()> {
        for step in self.source.recipes.steps(fields) {
            let field = address.offset(build, step.offset);
            self.call_drop(build, step.recipe, field)?;
        }
        Ok(())
    }

    fn drop_variants(
        &mut self,
        build: &mut Builder,
        address: Address,
        ty: TypeId,
        range: std::ops::Range<u32>,
    ) -> LowerResult<()> {
        let variants = self.source.recipes.variants(range);
        let Some(tag) = self.load_drop_tag(build, address, ty) else {
            for (_, fields) in variants {
                self.drop_fields(build, address, fields.clone())?;
            }
            return Ok(());
        };
        let end = build.allocate_block();
        for (variant, fields) in variants {
            let test = self.drop_tag_matches(build, tag, *variant);
            let yes = build.allocate_block();
            let no = build.allocate_block();
            build.end(End::Branch(test, yes, no));
            build.current = yes;
            self.drop_fields(build, address, fields.clone())?;
            build.end(End::Jump(end));
            build.current = no;
        }
        build.end(End::Jump(end));
        build.current = end;
        Ok(())
    }

    fn load_drop_tag(&self, build: &mut Builder, address: Address, ty: TypeId) -> Option<Tag> {
        if let Some(nullable) = self.layouts.nullable.get(&ty) {
            let native = self.carrier_type(nullable.carrier.base);
            let address = address.offset(build, nullable.carrier.offset);
            return Some(Tag::Nullable(
                build.load_memory(native, address.memory),
                native,
                *nullable,
            ));
        }
        if let Some(variant) = self.layouts.sole_variant(ty) {
            return Some(Tag::Known(variant));
        }
        let tag = self.layouts.get(ty)?.tag?;
        let (native, _) = super::integer(tag);
        Some(Tag::Integer(
            build.load_memory(native, address.memory),
            native,
            tag,
        ))
    }

    fn drop_tag_matches(&self, build: &mut Builder, tag: Tag, variant: u32) -> Operand {
        match tag {
            Tag::Known(only) => build.int(u128::from(only == variant)),
            Tag::Nullable(value, native, niche) => {
                self.test_niche(build, niche, native, value, variant)
            }
            Tag::Integer(value, native, tag) => {
                let expected = build.int(self.tag_bits(tag, variant));
                build.cmp(Cmp::Eq, native, value, expected)
            }
        }
    }

    fn drop_interval(
        &mut self,
        build: &mut Builder,
        address: Address,
        element: RecipeId,
        first: u64,
        end: Operand,
    ) -> LowerResult<()> {
        let first = build.int(first.into());
        self.drop_interval_from(build, address, element, first, end)?;
        Ok(())
    }

    pub(super) fn drop_interval_from(
        &mut self,
        build: &mut Builder,
        address: Address,
        element: RecipeId,
        first: Operand,
        end: Operand,
    ) -> LowerResult<()> {
        let stride = self.source.recipes.get(element).layout.size;
        let counter = build.slot(Ty::I64);
        let one = build.int(1);
        let header = build.allocate_block();
        let each = build.allocate_block();
        let exit = build.allocate_block();
        build.store(Ty::I64, first, counter);
        build.end(End::Jump(header));
        build.current = header;
        let index = build.load(Ty::I64, counter);
        let more = build.cmp(Cmp::ULt, Ty::I64, index, end);
        build.end(End::Branch(more, each, exit));
        build.current = each;
        let offset = build.element_index(index, stride);
        let element_address = address.indexed(build, offset);
        self.call_drop(build, element, element_address)?;
        let next = build.binary(Binary::Add, Ty::I64, index, one);
        build.store(Ty::I64, next, counter);
        build.end(End::Jump(header));
        build.current = exit;
        Ok(())
    }

    pub(super) fn drop_metadata(&self, kind: &Kind) -> Option<Ty> {
        match kind {
            Kind::Slice(_) => Some(Ty::I64),
            Kind::Object => Some(Ty::Ptr),
            Kind::Product(_, Some(tail)) => Some(self.unsized_metadata_type(*tail)),
            _ => None,
        }
    }
}
