//! Retyped slices keep byte bounds, logical length and allocation identity separate.
use super::{Constant, Failure, Machine, Read, Reader, TypeId};
use crate::{
    const_eval::{
        memory::{Range, Terminal},
        static_reads::ReadPurpose,
    },
    sema::values::{LocationId, Origin},
    types::{Kind, Primitive},
};

#[derive(Clone, Copy)]
pub(in crate::const_eval::memory) struct Sequence {
    root: LocationId,
    offset: u64,
    element: TypeId,
    length: u64,
}

impl Machine<'_, '_> {
    pub(in crate::const_eval::memory) fn selected_byte_sequence(
        &mut self,
        address: Constant,
        ty: TypeId,
    ) -> Result<Option<Sequence>, Failure> {
        if !matches!(
            self.evaluator.facts().types.kind(ty),
            Some(Kind::Slice(_) | Kind::Primitive(Primitive::Str))
        ) || !address.location().is_some_and(|location| {
            Reader::new(self.evaluator.facts())
                .location(location)
                .is_ok_and(|place| matches!(place.origin, Origin::ByteOffset { .. }))
        }) {
            return Ok(None);
        }
        let path = self.path(address)?;
        let Some(Terminal::Bytes { offset, ty: actual }) = path.terminal else {
            return Err("byte sequence lacks its normalized data address".into());
        };
        if !path.fields.is_empty() || actual != ty {
            return Err("byte sequence changed its retained type or allocation".into());
        }
        Ok(Some(Sequence {
            root: path.root,
            offset,
            element: Reader::new(self.evaluator.facts()).sequence_element(ty)?,
            length: address
                .length()
                .ok_or("byte sequence lacks length metadata")?,
        }))
    }

    pub(in crate::const_eval::memory) fn project_byte_sequence(
        &mut self,
        address: Constant,
        sequence: Sequence,
        from: u64,
        length: u64,
        ty: TypeId,
    ) -> Result<Constant, Failure> {
        if from
            .checked_add(length)
            .is_none_or(|end| end > sequence.length)
            || Reader::new(self.evaluator.facts()).sequence_element(ty)? != sequence.element
        {
            return Err("byte subsequence differs from its original bounds or element".into());
        }
        let (target, _) = self.evaluator.pointer_words(address)?;
        let crate::sema::values::WordTarget::Value(data) = target else {
            return Err("byte subsequence requires its actual data pointer".into());
        };
        let (word, charged) = self
            .evaluator
            .word_address(data, self.limits.steps.saturating_sub(self.work.steps))?;
        self.charge(charged)?;
        let offset = self
            .footprint(sequence.element)?
            .size
            .checked_mul(from)
            .and_then(|n| n.checked_add(sequence.offset))
            .ok_or("constant byte subsequence offset overflow")?;
        if word.root() != sequence.root || word.offset() != sequence.offset {
            return Err("byte subsequence changed its actual data origin".into());
        }
        self.retain_byte_sequence(word.with_offset(offset), ty, length)
    }

    fn byte_sequence_end(&mut self, sequence: Sequence) -> Result<u64, Failure> {
        let location = Reader::new(self.evaluator.facts()).location(sequence.root)?;
        let root = self.footprint(location.ty)?;
        let element = self.footprint(sequence.element)?;
        let span = element
            .size
            .checked_mul(sequence.length)
            .filter(|&span| i64::try_from(span).is_ok())
            .ok_or("byte sequence exceeds the target object size")?;
        let end = sequence
            .offset
            .checked_add(span)
            .filter(|&end| end <= root.size)
            .ok_or("byte sequence exceeds its original allocation")?;
        if root.align < element.align || !sequence.offset.is_multiple_of(u64::from(element.align)) {
            return Err("constant byte sequence is unaligned".into());
        }
        Ok(end)
    }

    pub(in crate::const_eval::memory) fn read_byte_sequence(
        &mut self,
        sequence: Sequence,
        purpose: ReadPurpose,
    ) -> Result<Read<Constant>, Failure> {
        self.byte_sequence_end(sequence)?;
        self.load_byte_sequence(sequence, purpose)
    }

    fn load_byte_sequence(
        &mut self,
        sequence: Sequence,
        purpose: ReadPurpose,
    ) -> Result<Read<Constant>, Failure> {
        if sequence.length == 0 {
            return self.evaluator.fields(&[], None).map(Read::Value);
        }
        let array = self
            .evaluator
            .intern_shared_array(sequence.element, sequence.length)?;
        self.footprint(array)?;
        let Some(backing) = self.prepare_byte_access(sequence.root, sequence.element, purpose)?
        else {
            return Ok(Read::Pending);
        };
        self.decode_byte_range(
            backing,
            sequence.offset,
            array,
            Range {
                from: 0,
                length: sequence.length,
            },
            purpose,
        )
    }

    pub(super) fn check_byte_sequence_reference(
        &mut self,
        address: Constant,
        ty: TypeId,
        sequence: Sequence,
        mutable: bool,
    ) -> Result<Read<Constant>, Failure> {
        let end = self.byte_sequence_end(sequence)?;
        if mutable {
            self.check_raw_write_authority(address, sequence.root, &(sequence.offset..end))?;
        }
        let location = Reader::new(self.evaluator.facts()).location(sequence.root)?;
        if let Origin::Static(owner) = location.origin {
            self.check_static_read(owner)?;
            if self.cycle_static_pending(owner) {
                if mutable || self.evaluator.facts().mutable_static(owner) {
                    return Err("cyclic byte references require immutable static storage".into());
                }
                if sequence.length != 0 {
                    if !self.cyclic_content_target(sequence.element)? {
                        return Err(
                            "cyclic byte sequence requires supported scalar or aggregate elements"
                                .into(),
                        );
                    }
                    self.defer_cycle_contents(
                        owner,
                        crate::const_eval::cyclic_storage::ByteDuty {
                            place: crate::const_eval::memory::BytePlace {
                                root: sequence.root,
                                offset: sequence.offset,
                                ty: sequence.element,
                            },
                            length: sequence.length,
                        },
                    )?;
                }
                return self.evaluator.share_reference(address, ty).map(Read::Value);
            }
        }
        if matches!(
            self.load_byte_sequence(sequence, ReadPurpose::ReferenceValidation)?,
            Read::Pending
        ) {
            return Ok(Read::Pending);
        }
        Ok(Read::Value(if mutable {
            address
        } else {
            self.evaluator.share_reference(address, ty)?
        }))
    }
}
