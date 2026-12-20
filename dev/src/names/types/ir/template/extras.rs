use super::guards::TemplateGuards;
use super::{
    BlockId, Body, BodyKind, Decode, Encode, Model, NonZeroU32, PromotedTemporary, ProofPayload,
    Rvalue, TemplateProof, TemplateStart, TemporaryEnd, ValueId, WireResult, Writer,
};
use crate::names::metadata::INLINE_PROMOTION;
use crate::names::types::store::CodegenHints;

const GUARDS: u8 = 1;
const PROMOTIONS: u8 = 2;
const CALLER_SITES: u8 = 4;
const HINT_SHIFT: u32 = 3;
const HINTS: u8 = (CodegenHints::INLINE_MASK | CodegenHints::COLD) << HINT_SHIFT;

impl TemplateProof<'_> {
    pub(super) fn tag(&self) -> u8 {
        match self {
            Self::Direct(_) => 1,
            Self::Inline(_) => 2,
        }
    }
}

impl Model {
    pub(super) fn write_extras(
        &self,
        body: &Body,
        start: TemplateStart,
        guards: Option<TemplateGuards<'_>>,
        wire: &mut Encode<'_>,
    ) -> WireResult<()> {
        // Initializers run in the constant evaluator, which owns their
        // temporary backing storage. Callable bodies need portable backing.
        let promotions = matches!(body.kind, BodyKind::Function(_))
            && self.promoted_temporaries.len() != start.promotions;
        let calls = self.portable_call_sites(body, start, wire)?;
        let flags = (u8::from(guards.is_some()) * GUARDS)
            | (u8::from(promotions) * PROMOTIONS)
            | (u8::from(!calls.is_empty()) * CALLER_SITES)
            | (body.hints.0 << HINT_SHIFT);
        if flags == 0 {
            return Ok(());
        }
        wire.row.byte(flags);
        if let Some(guards) = guards {
            guards.write(wire)?;
        }
        if promotions {
            wire.row
                .count(self.promoted_temporaries.len() - start.promotions)?;
            for index in body.values.indices() {
                if let Some(&PromotedTemporary::Local(operand)) =
                    self.promoted_temporaries.get(&index)
                {
                    wire.row.count(index - body.values.first())?;
                    wire.row.word(wire.inline.promotion(operand)?);
                }
            }
        }
        calls.write(wire)?;
        Ok(())
    }

    pub(super) fn write_proof(
        &self,
        body: &Body,
        start: TemplateStart,
        proof: TemplateProof<'_>,
        wire: &mut Encode<'_>,
    ) -> WireResult<()> {
        let out = &mut *wire.row;
        match proof {
            TemplateProof::Direct(proof) if wire.exports.proofs.is_some() => {
                wire.exports
                    .proofs
                    .as_mut()
                    .ok_or("missing shared proof table")?
                    .intern(out, |row| proof.write_metadata(row))?;
            }
            TemplateProof::Direct(proof) => out.row(|out| proof.write_metadata(out))?,
            TemplateProof::Inline(ordinal) => out.word(ordinal),
        }
        out.row(|out| self.write_loan_inputs(body, start.statements, out))
    }

    fn write_loan_inputs(
        &self,
        body: &Body,
        statement_base: u32,
        out: &mut Writer,
    ) -> WireResult<()> {
        let activations: Vec<_> = if self.two_phase.is_empty() {
            Vec::new()
        } else {
            body.values
                .indices()
                .filter_map(|index| {
                    self.two_phase
                        .get(&index)
                        .map(|call| (index - body.values.first(), call.index()))
                })
                .collect()
        };
        out.compact_count(activations.len())?;
        for (borrow, call) in activations {
            out.compact_count(borrow)?;
            out.compact_count(call)?;
        }
        let mut ends: Vec<_> = self.temporary_ends.iter().collect();
        ends.sort_unstable_by_key(|(value, _)| value.index());
        out.compact_count(ends.len())?;
        for (value, end) in ends {
            out.compact_count(value.index())?;
            out.compact_count(end.block.index())?;
            out.compact_word(end.statement - statement_base);
        }
        Ok(())
    }
}

impl Decode<'_, '_, '_> {
    pub(super) fn extras(
        &mut self,
        model: &mut Model,
        kind: BodyKind,
    ) -> WireResult<(Option<NonZeroU32>, CodegenHints)> {
        let flags = if self.input.row.finished() {
            0
        } else {
            self.input.row.byte()?
        };
        if flags & !(GUARDS | PROMOTIONS | CALLER_SITES | HINTS) != 0 {
            return Err("invalid metadata body extension flags");
        }
        let guard = if flags & GUARDS != 0 {
            Some(self.guards(model)?)
        } else {
            if self.guard_references != [0; 3] {
                return Err("missing metadata guard facts");
            }
            None
        };
        if flags & PROMOTIONS != 0 {
            if !matches!(kind, BodyKind::Function(_)) {
                return Err("metadata promotion requires a callable body");
            }
            let count = self.input.row.count(8)?;
            if count == 0 || count > self.bounds.values {
                return Err("invalid metadata promotion count");
            }
            for _ in 0..count {
                let value = self.index(self.bounds.values)?;
                let ordinal = self.input.row.word()?;
                let id = self.input.inline(
                    self.typed,
                    ordinal,
                    self.owner,
                    INLINE_PROMOTION,
                    model.values[value].ty,
                )?;
                if model
                    .promoted_temporaries
                    .insert(value, PromotedTemporary::Imported(id))
                    .is_some()
                {
                    return Err("duplicate metadata promotion value");
                }
                self.inline.push(id);
            }
        }
        if flags & CALLER_SITES != 0 {
            self.read_caller_sites(model, kind)?;
        }
        Ok((guard, CodegenHints(flags >> HINT_SHIFT)))
    }

    pub(super) fn read_proof(
        &mut self,
        model: &mut Model,
        tag: u8,
    ) -> WireResult<Option<ProofPayload>> {
        let proof = match tag {
            0 => return Ok(None),
            1 => self
                .input
                .proof_payload()?
                .map(|(krate, range)| ProofPayload::Direct(krate, range)),
            2 => self
                .input
                .shared_inline_proof(self.owner)?
                .map(ProofPayload::Inline),
            _ => return Err("invalid metadata region proof tag"),
        };
        let inputs = self.input.row.bytes()?;
        if proof.is_some() {
            model.read_loan_inputs(inputs)?;
            model.reference_operation = Some(self.input.source);
        }
        Ok(proof)
    }
}

impl Model {
    fn read_loan_inputs(&mut self, data: &[u8]) -> WireResult<()> {
        let mut row = crate::names::metadata::Reader::new(data);
        for _ in 0..row.compact_count(2)? {
            let borrow = row.compact_word()? as usize;
            let call = row.compact_word()? as usize;
            if !matches!(self.values.get(borrow).map(|value| value.kind), Some(Rvalue::Borrow(_, kind)) if kind.mutable())
                || !matches!(
                    self.values.get(call).map(|value| value.kind),
                    Some(Rvalue::Call { .. })
                )
                || self.two_phase.insert(borrow, ValueId::new(call)).is_some()
            {
                return Err("invalid metadata two-phase borrow activation");
            }
        }
        for _ in 0..row.compact_count(3)? {
            let value = row.compact_word()? as usize;
            let block = row.compact_word()? as usize;
            let statement = row.compact_word()?;
            if value >= self.values.len()
                || self.blocks.get(block).is_none_or(|block| {
                    statement < block.statements.start || statement > block.statements.end
                })
                || self
                    .temporary_ends
                    .insert(
                        ValueId::new(value),
                        TemporaryEnd {
                            block: BlockId::new(block),
                            statement,
                        },
                    )
                    .is_some()
            {
                return Err("invalid metadata temporary end");
            }
        }
        row.finish()
    }
}
