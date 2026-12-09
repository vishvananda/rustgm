//! Source const size/alignment reads typed metadata, never the pointee's contents.
use super::{Constant, Failure, Frame, Machine, code::Code, executed_calls::Answer};
use crate::{
    resolve::model::DefId,
    sema::{
        model::Scalar,
        values::{Metadata, PointerLayout, Reader, TailExtent},
    },
    support::bindings::SourceIntrinsic,
    types::{Kind, Primitive, TypeId, callable::Convention, instance::Instance},
};

pub(super) fn is_operation(kind: SourceIntrinsic) -> bool {
    matches!(kind, SourceIntrinsic::Declaration(identity)
        if matches!(identity.name(), "size_of_val" | "align_of_val"))
}

const USIZE: TypeId = TypeId::primitive(Primitive::Usize);

impl Machine<'_, '_> {
    pub(super) fn source_pointed_extent(
        &mut self,
        body: &Code,
        frame: &Frame,
        position: u32,
        target: Instance,
    ) -> Result<Option<Answer>, Failure> {
        let facts = self.evaluator.facts();
        let Some(Kind::FunctionItem {
            item, signature, ..
        }) = facts.types.kind(target.ty())
        else {
            return Ok(None);
        };
        let definition = DefId(item.0);
        let Some(name @ ("size_of_val" | "align_of_val")) =
            Reader::new(facts).source_direct_intrinsic(definition)?
        else {
            return Ok(None);
        };
        let Some(Kind::Function {
            bound_regions: 0,
            parameters,
            result: USIZE,
            unsafe_: true,
            convention: Convention::RUST,
        }) = facts.types.kind(signature)
        else {
            return Err(
                "source value layout requires its actual unsafe const Rust signature".into(),
            );
        };
        let Some(&[input]) = facts.types.list(parameters) else {
            return Err("source value layout requires exactly one raw pointer".into());
        };
        let arguments = super::reached_layout::checked_call_arguments(
            facts,
            body,
            frame,
            position,
            target,
            (definition, USIZE),
        )?;
        let Some(&[pointer]) = body
            .arguments
            .get(arguments.start as usize..arguments.end as usize)
        else {
            return Err("source value layout lost its evaluated pointer argument".into());
        };
        let referent = pointed_type(facts, body, pointer, input)?;
        let pointer = Self::value(frame, pointer)?;
        facts
            .source_bindings
            .as_deref()
            .ok_or("source value layout catalog disappeared")?
            .check_const_call(definition)?;
        self.bodies.validate_entry(frame.body)?;
        if self
            .bodies
            .code(frame.body)
            .is_none_or(|actual| !std::ptr::eq(actual, body))
        {
            return Err("source value layout belongs to another reached caller".into());
        }
        let bytes = self.pointed_extent(referent, pointer, name == "size_of_val")?;
        self.work.calls += 1;
        Ok(Some(Answer::Ready(Constant::scalar(Scalar::Integer(
            u128::from(bytes),
        )))))
    }

    pub(in crate::const_eval) fn pointed_extent(
        &mut self,
        ty: TypeId,
        pointer: Constant,
        size: bool,
    ) -> Result<u64, Failure> {
        self.charge(64)?;
        let (shape, work) = self.evaluator.value_layout_metadata(ty)?;
        self.charge(work)?;
        let object = match shape {
            PointerLayout::Thin => {
                let (bytes, align) = self.type_extent(ty)?;
                return Ok(if size { bytes } else { u64::from(align) });
            }
            PointerLayout::Length => None,
            PointerLayout::VTable(end) => {
                let Some(Metadata::Object { concrete, target }) = pointer.metadata() else {
                    return Err("source value layout lost its actual vtable".into());
                };
                if self.erased_word_type(end)? != self.erased_word_type(target)? {
                    return Err("source value layout changed its vtable bound type".into());
                }
                Some(self.type_extent(concrete)?)
            }
        };
        let extent = self.tail_extent(ty)?;
        let alignment = object.map(|(_, alignment)| alignment);
        if size {
            self.wide_extent(ty, pointer, extent, object)
        } else {
            Ok(u64::from(extent.alignment(alignment)?))
        }
    }

    fn wide_extent(
        &mut self,
        mut ty: TypeId,
        pointer: Constant,
        mut extent: TailExtent,
        object: Option<(u64, u32)>,
    ) -> Result<u64, Failure> {
        let mut levels = Vec::new();
        while let Some(tail) = extent.tail() {
            levels
                .try_reserve(1)
                .map_err(|_| "constant pointed extent allocation failed")?;
            self.reserve_cells(levels.capacity())?;
            levels.push(extent);
            ty = tail;
            extent = self.tail_extent(ty)?;
        }
        let mut bytes = self.pointed_leaf_size(ty, pointer, object)?;
        let object_alignment = object.map(|(_, align)| align);
        for layer in levels.into_iter().rev() {
            bytes = layer.extend(bytes, object_alignment)?;
        }
        Ok(bytes)
    }

    fn pointed_leaf_size(
        &mut self,
        ty: TypeId,
        pointer: Constant,
        object: Option<(u64, u32)>,
    ) -> Result<u64, Failure> {
        let length = |machine: &Self| -> Result<u64, Failure> {
            Reader::new(machine.evaluator.facts())
                .pointer_text_length(pointer)?
                .ok_or_else(|| "source value layout lost its actual length".into())
        };
        let bytes = match self.evaluator.facts().types.kind(ty) {
            Some(Kind::Primitive(Primitive::Str)) => length(self)?,
            Some(Kind::Slice(element)) => length(self)?
                .checked_mul(self.type_extent(element)?.0)
                .ok_or("constant slice extent overflows usize")?,
            Some(Kind::Dynamic { .. }) => object.ok_or("constant object lost its layout")?.0,
            _ => return Err("source value layout requires its actual storage tail".into()),
        };
        Ok(TailExtent::bounded_size(bytes)?)
    }

    fn tail_extent(&mut self, ty: TypeId) -> Result<TailExtent, Failure> {
        let (extent, work) = self.evaluator.value_tail_extent(ty)?;
        self.charge(work)?;
        Ok(extent)
    }

    fn type_extent(&mut self, ty: TypeId) -> Result<(u64, u32), Failure> {
        let (layout, work) = self
            .evaluator
            .address_layout(ty, self.limits.steps.saturating_sub(self.work.steps))?;
        self.charge(work)?;
        Ok((layout.size, layout.align))
    }
}

fn pointed_type(
    facts: &crate::sema::model::Declarations,
    body: &Code,
    pointer: crate::body::ir::ValueId,
    input: TypeId,
) -> Result<TypeId, Failure> {
    let Some(Kind::Pointer { mutable: false, .. }) = facts.types.kind(input) else {
        return Err("source value layout requires its original const raw pointer type".into());
    };
    let actual = body
        .values
        .get(pointer.0 as usize)
        .ok_or("source value layout lost its input")?;
    let Some(Kind::Pointer {
        mutable: false,
        pointee,
    }) = facts.types.kind(actual.ty)
    else {
        return Err("source value layout argument is not its actual const raw pointer".into());
    };
    if !Reader::new(facts).same_storage_type(actual.ty, input) {
        return Err("source value layout changed its pointer type".into());
    }
    Ok(facts.types.storage_head(pointee)?)
}
