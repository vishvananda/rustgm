//! Selected CFG operations reuse the canonical constant arithmetic and value arena.
use super::{Constant, Failure, Frame, Machine, ValueId};
use crate::{
    body::ir::{Rvalue, ValueList},
    sema::{
        model::Scalar,
        values::{Metadata, Overflow, Reader},
    },
    types::{Kind, instance::Instance},
};

pub(super) fn boolean(value: Constant) -> Result<bool, Failure> {
    if let Scalar::Boolean(value) = value.as_scalar()? {
        Ok(value)
    } else {
        Err("constant condition has no boolean value".into())
    }
}
pub(super) fn integer(value: Constant) -> Result<u128, Failure> {
    if let Scalar::Integer(value) = value.as_scalar()? {
        Ok(value)
    } else {
        Err("constant index has no integer value".into())
    }
}
impl Machine<'_, '_> {
    pub(super) fn arguments(
        &mut self,
        frame: &Frame,
        list: ValueList,
    ) -> Result<Vec<Constant>, Failure> {
        let body = self.bodies[frame.body].clone();
        let arguments = body
            .arguments
            .get(list.start as usize..list.end as usize)
            .ok_or("invalid constant argument range")?;
        self.charge(arguments.len())?;
        arguments.iter().map(|&id| Self::value(frame, id)).collect()
    }
    #[expect(
        clippy::too_many_lines,
        reason = "One exhaustive typed rvalue dispatch preserves the checked CFG operation and its execution semantics together"
    )]
    pub(super) fn evaluate(
        &mut self,
        frame: &mut Frame,
        id: ValueId,
    ) -> Result<Option<(usize, Vec<Constant>, ValueId)>, Failure> {
        let body = self.bodies[frame.body].clone();
        let value = body
            .values
            .get(id.0 as usize)
            .ok_or("missing constant rvalue")?;
        let ty = value.ty;
        let result = match value.kind {
            Rvalue::Assembly { .. } | Rvalue::AssemblyOutput { .. } => {
                return Err("inline assembly is not permitted in constant evaluation".into());
            }
            Rvalue::InlineInstance(_) => Self::value(frame, id)?,
            Rvalue::Intrinsic {
                intrinsic,
                instance,
                arguments,
            } => {
                let inputs = self.arguments(frame, arguments)?;
                let Some(value) = self.intrinsic(intrinsic, instance, &inputs)? else {
                    return Ok(None);
                };
                value
            }
            Rvalue::Scalar(id) => Constant::scalar(
                *body
                    .scalars
                    .get(id.0 as usize)
                    .ok_or("missing constant scalar")?,
            ),
            Rvalue::Unit => self.evaluator.fields(&[], None)?,
            Rvalue::Await { .. } => return Err("await cannot run in constant evaluation".into()),
            Rvalue::Yield { .. } | Rvalue::Generator { .. } => {
                return Err(
                    "constant generator operations require their checked state machine".into(),
                );
            }
            Rvalue::Union { field, value } => {
                self.make_union(ty, field, Self::value(frame, value)?)?
            }
            Rvalue::Aggregate { fields, variant } => {
                let arguments = self.arguments(frame, fields)?;
                self.evaluator.fields(&arguments, variant)?
            }
            Rvalue::Repeat { value, .. } => {
                let Some(Kind::Array { length, .. }) = self.evaluator.facts().types.kind(ty) else {
                    return Err("constant repeat lacks concrete array length".into());
                };
                self.evaluator.repeat(Self::value(frame, value)?, length)?
            }
            Rvalue::Constrain(value) => self.evaluator.constrain(
                Self::value(frame, value)?,
                body.values[value.0 as usize].ty,
                ty,
            )?,
            Rvalue::Reify(value) => self
                .evaluator
                .reify(body.values[value.0 as usize].ty, Self::value(frame, value)?)?,
            Rvalue::ConstArgument(id) => Constant::argument(&self.evaluator.facts().types, id)?
                .ok_or("constant value retains an unresolved const parameter")?,
            Rvalue::Function(_) => Constant::function(
                body.callable_target(Instance::new(&self.evaluator.facts().types, ty)?),
            ),
            Rvalue::Constant(definition) => match self.constant_definition(definition, ty)? {
                ConstantStep::Value(value) => value,
                ConstantStep::Enter(index) => return Ok(Some((index, Vec::new(), id))),
                ConstantStep::Pending => return Ok(None),
            },
            Rvalue::InlineConstant(source) => {
                if let Some(value) = Reader::new(self.evaluator.facts()).inline(source) {
                    value
                } else if let Some(&index) = self.bodies.expressions.get(&source) {
                    return Ok(Some((index, Vec::new(), id)));
                } else {
                    self.waiting = Some(super::Requirement::InlineBody { source, result: ty });
                    return Ok(None);
                }
            }
            Rvalue::SourceAssociated(source) => {
                let enclosing =
                    body.owner
                        .source_caller(self.evaluator.facts(), body.source, body.instance)?;
                source.validate_use(
                    self.evaluator.facts(),
                    body.source
                        .source()
                        .ok_or("source operand has an imported caller")?,
                    enclosing,
                    ty,
                )?;
                let (selected, _) = self.evaluator.checked_source(source)?;
                let index = self
                    .bodies
                    .sources
                    .as_deref()
                    .and_then(|map| map.get(&source))
                    .map(|&(index, _)| index);
                if index.is_none() {
                    self.waiting = Some(super::Requirement::SourceAssociatedBody(source));
                    return Ok(None);
                }
                if let Some(value) = Reader::new(self.evaluator.facts()).associated(selected) {
                    value
                } else {
                    return Ok(Some((
                        index.ok_or("missing proved source initializer body")?,
                        Vec::new(),
                        id,
                    )));
                }
            }
            Rvalue::AssociatedConstant(instance) => {
                if let Some(value) = Reader::new(self.evaluator.facts()).associated(instance) {
                    value
                } else if let Some(&index) = self
                    .bodies
                    .associated
                    .as_deref()
                    .and_then(|map| map.get(&(instance, ty)))
                {
                    return Ok(Some((index, Vec::new(), id)));
                } else {
                    self.waiting = Some(super::Requirement::AssociatedBody {
                        instance,
                        result: ty,
                    });
                    return Ok(None);
                }
            }
            Rvalue::Text(text) => self.evaluator.text_literal(text, ty)?,
            Rvalue::Reborrow { .. } => {
                let Some(value) = self.value_reborrow(frame, id)? else {
                    return Ok(None);
                };
                value
            }
            Rvalue::Read(place) => {
                let Some(address) = self.place(frame, place)? else {
                    return Ok(None);
                };
                let Some(value) = self.read(address)? else {
                    return Ok(None);
                };
                value
            }
            Rvalue::Address(place) => {
                let Some(place) = self.address_place(frame, place)? else {
                    return Ok(None);
                };
                if let Some(union) = place.union {
                    self.path(place.address)?;
                    let (value, work) = self.evaluator.union_address(
                        place.address,
                        union.owner,
                        union.field,
                        self.limits.steps.saturating_sub(self.work.steps),
                    )?;
                    self.charge(work)?;
                    value
                } else {
                    place.address
                }
            }
            Rvalue::Borrow { place, .. } => {
                let Some(place) = self.address_place(frame, place)? else {
                    return Ok(None);
                };
                let shared = matches!(
                    self.evaluator.facts().types.kind(ty),
                    Some(Kind::Reference { mutable: false, .. })
                );
                let value = if place.union.is_some() {
                    let Some(address) = self.union_reference(place, !shared)? else {
                        return Ok(None);
                    };
                    address
                } else if place.raw.is_some() {
                    let address = if shared {
                        self.shared_raw_reference(place)?
                    } else {
                        self.mutable_raw_reference(place)?
                    };
                    let Some(address) = address else {
                        return Ok(None);
                    };
                    address
                } else if shared {
                    place.address.restrict_shared()
                } else {
                    place.address
                };
                self.evaluator.adjust_reference(value, place.ty, ty)?
            }
            Rvalue::Unary {
                operator,
                operand,
                literal,
            } => self.evaluator.unary(
                operator,
                body.values[operand.0 as usize].ty,
                Self::value(frame, operand)?,
                literal,
                Overflow::Checked,
            )?,
            Rvalue::Binary {
                operator,
                left,
                right,
                ..
            } => self.evaluator.binary(
                operator,
                body.values[left.0 as usize].ty,
                Self::value(frame, left)?,
                Self::value(frame, right)?,
                Overflow::Checked,
            )?,
            Rvalue::Cast { kind, operand, .. } => {
                let Some(value) = self.cast(
                    kind,
                    body.values[operand.0 as usize].ty,
                    ty,
                    Self::value(frame, operand)?,
                )?
                else {
                    return Ok(None);
                };
                value
            }
            Rvalue::Call {
                callee, arguments, ..
            } => {
                let target = Self::value(frame, callee)?
                    .as_function()
                    .ok_or("constant call lacks a selected function item")?;
                let Some(Kind::FunctionItem { item, .. }) =
                    self.evaluator.facts().types.kind(target.ty())
                else {
                    return Err("constant callable lost its item identity".into());
                };
                let definition = crate::resolve::model::DefId(item.0);
                match self.source_selector_call(&body, frame, id)? {
                    super::executed_calls::Selected::Unrelated => {}
                    super::executed_calls::Selected::Pending => return Ok(None),
                    super::executed_calls::Selected::Enter(index, arguments) => {
                        return Ok(Some((index, arguments, id)));
                    }
                }
                let arguments = self.arguments(frame, arguments)?;
                if let Some(variant) = self.evaluator.facts().members.constructor(definition) {
                    self.evaluator.fields(&arguments, Some(variant))?
                } else {
                    if !matches!(
                        self.evaluator
                            .facts()
                            .types
                            .kind(body.values[callee.0 as usize].ty),
                        Some(Kind::FunctionItem { .. })
                    ) {
                        return Err(
                            "non-const calls are not allowed during constant execution".into()
                        );
                    }
                    match self.function_call(
                        &body,
                        frame,
                        target,
                        super::function_calls::Form::Direct,
                    )? {
                        super::function_calls::Outcome::Constant(value) => value,
                        super::function_calls::Outcome::Pending => return Ok(None),
                        super::function_calls::Outcome::Enter(index) => {
                            return Ok(Some((index, arguments, id)));
                        }
                    }
                }
            }
            Rvalue::Invoke { .. } => return self.invoke(&body, frame, id),
            Rvalue::Unsize { value, conversion } => {
                let value = Self::value(frame, value)?;
                match conversion {
                    crate::types::unsizing::Conversion::Slice(array) => {
                        let Some(Kind::Array { length, .. }) =
                            self.evaluator.facts().types.kind(array)
                        else {
                            return Err("constant unsizing lacks concrete array length".into());
                        };
                        value.unsize(length)?
                    }
                    crate::types::unsizing::Conversion::Object { concrete, target } => {
                        value.with_metadata(Metadata::Object { concrete, target })?
                    }
                    crate::types::unsizing::Conversion::Upcast { target, .. } => {
                        value.upcast(target)?
                    }
                    crate::types::unsizing::Conversion::Nominal { .. } => {
                        return Err("constant nominal coercion requires its checked aggregate conversion plan".into());
                    }
                    crate::types::unsizing::Conversion::Bound { .. } => {
                        return Err(
                            "constant bound unsizing requires its resolved instance conversion"
                                .into(),
                        );
                    }
                }
            }
            Rvalue::Validate(place) => {
                let Some(address) = self.place(frame, place)? else {
                    return Ok(None);
                };
                let Some(_) = self.read(address)? else {
                    return Ok(None);
                };
                self.evaluator.fields(&[], None)?
            }
            Rvalue::IsVariant { place, variant } => {
                let Some(address) = self.place(frame, place)? else {
                    return Ok(None);
                };
                let super::memory::Read::Value(actual) = self.read_active_variant(address)? else {
                    return Ok(None);
                };
                Constant::scalar(Scalar::Boolean(actual == variant))
            }
            Rvalue::Length(place) => {
                let Some(address) = self.place(frame, place)? else {
                    return Ok(None);
                };
                let length = self.sequence_length(address)?;
                Constant::scalar(Scalar::Integer(u128::from(length)))
            }
            Rvalue::TextEquals { .. } => {
                return Err("constant text pattern execution is not implemented".into());
            }
        };
        frame.values[id.0 as usize] = Some(result);
        frame.temporaries.remove(&id);
        Ok(None)
    }

    fn constant_definition(
        &mut self,
        definition: crate::resolve::model::DefId,
        ty: crate::types::TypeId,
    ) -> Result<ConstantStep, Failure> {
        let facts = self.evaluator.facts();
        if let Some(value) = Reader::new(facts).definition(definition) {
            return Ok(ConstantStep::Value(value));
        }
        if let Some(&index) = self.bodies.definitions.get(&definition) {
            return Ok(ConstantStep::Enter(index));
        }
        if facts.initializer_index(definition).is_none()
            && facts
                .crates
                .as_deref()
                .map(|linkage| linkage.constant_initializer(facts, definition))
                .transpose()?
                .flatten()
                .is_some()
        {
            let instance = crate::sema::values::Instance {
                definition,
                arguments: crate::types::GenericArgs::EMPTY,
            };
            if let Some(value) = Reader::new(facts).associated(instance) {
                return Ok(ConstantStep::Value(value));
            }
            if let Some(&index) = self
                .bodies
                .associated
                .as_deref()
                .and_then(|map| map.get(&(instance, ty)))
            {
                return Ok(ConstantStep::Enter(index));
            }
            self.waiting = Some(super::Requirement::AssociatedBody {
                instance,
                result: ty,
            });
            return Ok(ConstantStep::Pending);
        }
        self.waiting = Some(super::Requirement::InitializerBody(definition));
        Ok(ConstantStep::Pending)
    }

    fn value_reborrow(
        &mut self,
        frame: &mut Frame,
        operation: ValueId,
    ) -> Result<Option<Constant>, Failure> {
        let body = self.bodies[frame.body].clone();
        let selected = body.value_reborrow(self.evaluator.facts(), operation)?;
        let source = self.footprint(selected.source)?;
        let target = self.footprint(selected.target)?;
        if source.size != target.size || source.align != target.align {
            return Err("value reborrow requires matching physical storage profiles".into());
        }
        if !selected.mutable {
            if let Some(field) = selected.field {
                let a = self.reborrow_field(selected.source, field.source, field.source_ty)?;
                let b = self.reborrow_field(selected.target, field.target, field.target_ty)?;
                if a != b {
                    return Err("shared value reborrow requires matching data-field storage".into());
                }
            } else if source.size != 0 {
                return Err("fieldless shared value reborrow requires zero-sized storage".into());
            }
        }
        let Some(place) = self.place(frame, selected.place)? else {
            return Ok(None);
        };
        let Some(value) = self.read(place)? else {
            return Ok(None);
        };
        if selected.mutable {
            return Ok(Some(value));
        }
        match self.transmute_value(selected.source, selected.target, value)? {
            super::memory::Read::Value(value) => Ok(Some(value)),
            super::memory::Read::Pending => Ok(None),
        }
    }

    fn reborrow_field(
        &mut self,
        owner: crate::types::TypeId,
        field: crate::sema::members::Selection,
        ty: crate::types::TypeId,
    ) -> Result<(u64, u64, u32), Failure> {
        let index = match field {
            crate::sema::members::Selection::Tuple(index) => index,
            crate::sema::members::Selection::Nominal(field) => self
                .evaluator
                .facts()
                .members
                .ordinal(field)
                .ok_or("value reborrow data field lacks an actual ordinal")?,
        };
        let (physical, offset) = self.storage_offset(owner, &[u64::from(index)])?;
        let physical = self.footprint(physical)?;
        let actual = self.footprint(ty)?;
        if physical.size != actual.size || physical.align != actual.align {
            return Err("value reborrow data field differs from its physical storage".into());
        }
        Ok((offset, actual.size, actual.align))
    }
}

enum ConstantStep {
    Value(Constant),
    Enter(usize),
    Pending,
}
