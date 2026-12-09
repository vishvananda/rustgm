//! Demand shared glue and emit selected cleanup with bounded iterative work.
mod emit;
pub(super) mod unwind;
use super::{address::Address, context::Context};
use crate::{
    borrow::destruction::{Condition, Plan, glue},
    lowir::{
        builder::Builder,
        program::{Function, Operand, SlotId, SymbolId},
        vocabulary::Type,
    },
    types::TypeId,
};

#[derive(Default)]
pub(super) struct State {
    flags: Vec<SlotId>,
    work: Vec<emit::Work>,
    steps: usize,
    /// An unsized recipe's own pointer metadata, which its tail shares.
    metadata: Option<crate::lowir::program::Value>,
}
impl State {
    pub fn allocate(&mut self, builder: &mut Builder, plan: &Plan) -> Result<(), &'static str> {
        for _ in &plan.flags {
            self.flags.push(builder.slot(Type::U8)?);
        }
        Ok(())
    }
    pub fn initialize(&mut self, builder: &mut Builder) -> Result<(), &'static str> {
        let end = u32::try_from(self.flags.len()).map_err(|_| "too many cleanup flags")?;
        self.write(builder, glue::Range { start: 0, end }, false)
    }
    pub fn write(
        &mut self,
        builder: &mut Builder,
        range: glue::Range,
        initialized: bool,
    ) -> Result<(), &'static str> {
        self.charge((range.end.saturating_sub(range.start)) as usize)?;
        let slots = self
            .flags
            .get(range.start as usize..range.end as usize)
            .ok_or("invalid cleanup flag interval")?;
        if slots.is_empty() {
            return Ok(());
        }
        let value = builder.integer(Type::U8, u128::from(initialized))?;
        for &slot in slots {
            builder.store(value, Operand::Slot(slot))?;
        }
        Ok(())
    }
    pub fn transfer_flag(
        &self,
        builder: &mut Builder,
        flag: u32,
        frame: Operand,
        restore: bool,
    ) -> Result<(), &'static str> {
        let slot = *self
            .flags
            .get(flag as usize)
            .ok_or("missing saved cleanup flag slot")?;
        let (source, target) = if restore {
            (frame, Operand::Slot(slot))
        } else {
            (Operand::Slot(slot), frame)
        };
        let actual = builder.load(Type::U8, source)?;
        builder.store(actual, target)
    }
    fn charge(&mut self, count: usize) -> Result<(), &'static str> {
        self.steps = self
            .steps
            .checked_add(count)
            .filter(|n| *n <= 32_000_000)
            .ok_or("cleanup emission work budget exceeded")?;
        Ok(())
    }
}
impl Context<'_> {
    pub fn demand_drop(&mut self, id: glue::Id) -> Result<SymbolId, &'static str> {
        if let Some(Some(symbol)) = self.drop_symbols.get(id.0 as usize) {
            return Ok(*symbol);
        }
        let recipe = self
            .destruction
            .and_then(|proof| proof.recipes().get(id))
            .ok_or("missing proved destructor recipe")?;
        let signature = match self.glue_metadata(recipe)? {
            Some(metadata) => self
                .output
                .signature(&[Type::Ptr, metadata], Type::Void, false)?,
            None => self.output.signature(&[Type::Ptr], Type::Void, false)?,
        };
        let symbol = self.output.declare(
            self.internal_name(format!("rg.drop.{}", id.0))?,
            signature,
            false,
        )?;
        *self
            .drop_symbols
            .get_mut(id.0 as usize)
            .ok_or("invalid destructor demand index")? = Some(symbol);
        self.drop_queue.push(id);
        Ok(symbol)
    }
}
impl Context<'_> {
    /// The metadata a recipe's entry receives beside its data pointer: a
    /// slice's length or an object's vtable, also for a struct whose tail is
    /// one, as rustc's `drop_in_place` takes a wide pointer to it.
    pub(super) fn glue_metadata(
        &mut self,
        recipe: &glue::Recipe,
    ) -> Result<Option<Type>, &'static str> {
        match recipe.kind {
            glue::Shape::Slice { .. } => return Ok(Some(Type::I64)),
            glue::Shape::Dynamic => return Ok(Some(Type::Ptr)),
            _ => {}
        }
        if !self.wide_referent(recipe.ty)? {
            return Ok(None);
        }
        match self
            .layouts
            .pointer_metadata(self.types, self.aggregates, recipe.ty)?
        {
            crate::abi::metadata::Metadata::Thin => Ok(None),
            crate::abi::metadata::Metadata::Length => Ok(Some(Type::I64)),
            crate::abi::metadata::Metadata::VTable(_) => Ok(Some(Type::Ptr)),
            crate::abi::metadata::Metadata::Unknown(_) => {
                Err("cleanup referent has unresolved metadata")
            }
        }
    }
}
pub(super) fn cleanup(
    context: &mut Context<'_>,
    builder: &mut Builder,
    state: &mut State,
    plan: &Plan,
    (node, ty, base): (crate::borrow::destruction::NodeId, TypeId, Address),
    unwind: Option<&mut unwind::Unwind>,
) -> Result<(), &'static str> {
    let mut emitter = emit::Emitter {
        context,
        builder,
        state,
        plan: Some(plan),
        unwind,
    };
    emitter.selected(node, ty, base)
}
pub(super) fn glue(context: &mut Context<'_>, id: glue::Id) -> Result<Function, &'static str> {
    let mut builder = Builder::default();
    let entry = builder.block()?;
    builder.enter(entry)?;
    let mut state = State::default();
    let mut unwind =
        if context.ledger.panic_strategy == crate::support::runtime_checks::PanicStrategy::Unwind {
            let recipe = context
                .destruction
                .and_then(|proof| proof.recipes().get(id))
                .ok_or("missing proved unwind cleanup recipe")?;
            unwind::Unwind::needed(recipe)
                .then(|| unwind::Unwind::new(&mut builder, true))
                .transpose()?
        } else {
            None
        };
    let mut emitter = emit::Emitter {
        context,
        builder: &mut builder,
        state: &mut state,
        plan: None,
        unwind: unwind.as_mut(),
    };
    emitter.recipe(id)?;
    if let Some(unwind) = unwind {
        unwind.finish(context, &mut builder, None)?;
    }
    builder.terminate(crate::lowir::program::Terminator::Return(None))?;
    builder.finish()
}
