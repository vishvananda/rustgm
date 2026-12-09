//! Preserve f16/f128 payloads without routing through a narrower float ABI.
use super::{Lower, Selected, ir, math_intrinsics::validate_uniform_signature};
use crate::{
    lowir::{
        builder::Builder,
        program::{Terminator, Value},
        vocabulary::{Binary, Predicate, Type},
    },
    sema::compiler_items::ieee_extrema::Operation,
    types::{Primitive, TypeId},
};

impl Lower<'_, '_, '_> {
    pub(super) fn source_wide_extremum(
        &mut self,
        operation: Operation,
        callee: TypeId,
        signature: TypeId,
        arguments: ir::ValueList,
        result: TypeId,
    ) -> Result<Selected, &'static str> {
        validate_uniform_signature(
            self.context.types,
            callee,
            signature,
            result,
            operation.ty(),
            2,
        )?;
        let carrier = if result == TypeId::primitive(Primitive::F16) {
            Type::I16
        } else if result == TypeId::primitive(Primitive::F128) {
            Type::I128
        } else {
            return Err("wide extremum requires its exact floating result");
        };
        let Some(&[left, right]) = self
            .body
            .arguments
            .get(arguments.start as usize..arguments.end as usize)
        else {
            return Err("wide extremum lost its two real operands");
        };
        self.context
            .require_reached_body(self.body_index, self.body)?;
        let left = self.extremum_bits(left, result, carrier)?;
        let right = self.extremum_bits(right, result, carrier)?;
        let result = self
            .allocate(result)?
            .ok_or("wide extremum lost its result payload")?;
        let (nan, take_left, quiet) = conditions(&mut self.builder, operation, left, right)?;
        let canonical = self.builder.block()?;
        let ordered = self.builder.block()?;
        let choose_left = self.builder.block()?;
        let choose_right = self.builder.block()?;
        let join = self.builder.block()?;
        self.builder.terminate(Terminator::Branch {
            condition: nan.operand,
            yes: canonical,
            no: ordered,
        })?;
        self.builder.enter(ordered)?;
        self.builder.terminate(Terminator::Branch {
            condition: take_left.operand,
            yes: choose_left,
            no: choose_right,
        })?;
        for (block, bits) in [
            (canonical, quiet),
            (choose_left, left),
            (choose_right, right),
        ] {
            self.builder.enter(block)?;
            self.builder.store(bits, result.operand)?;
            self.builder.terminate(Terminator::Jump(join))?;
        }
        self.builder.enter(join)?;
        Ok(Selected::Object(result))
    }

    fn extremum_bits(
        &mut self,
        id: ir::ValueId,
        result: TypeId,
        carrier: Type,
    ) -> Result<Value, &'static str> {
        if self.input_type(id)? != result {
            return Err("wide extremum operand differs from its exact floating signature");
        }
        let Selected::Object(address) = self.value(id)? else {
            return Err("wide extremum operand did not retain its original payload");
        };
        self.builder.load(carrier, address.operand)
    }
}

fn conditions(
    builder: &mut Builder,
    operation: Operation,
    left: Value,
    right: Value,
) -> Result<(Value, Value, Value), &'static str> {
    let ty = left.ty;
    let (sign, limit, quiet) = operation.format()?;
    let mask = builder.integer(ty, sign - 1)?;
    let limit = builder.integer(ty, limit)?;
    let quiet = builder.integer(ty, quiet)?;
    let abs_left = builder.binary(Binary::And, left, mask)?;
    let abs_right = builder.binary(Binary::And, right, mask)?;
    let left_nan = builder.compare(Predicate::Ugt, abs_left, limit)?;
    let right_nan = builder.compare(Predicate::Ugt, abs_right, limit)?;
    let left = key(builder, left, sign)?;
    let right = key(builder, right, sign)?;
    let comparison = if operation.minimum() {
        Predicate::Ult
    } else {
        Predicate::Ugt
    };
    let ordered = builder.compare(comparison, left, right)?;
    if !operation.ignores_one_nan() {
        return Ok((
            builder.binary(Binary::Or, left_nan, right_nan)?,
            ordered,
            quiet,
        ));
    }

    let nan = builder.binary(Binary::And, left_nan, right_nan)?;
    // Number extrema may pick either signed zero. Choose the right input,
    // matching the exact constant implementation's equal-input selection.
    let any_magnitude = builder.binary(Binary::Or, abs_left, abs_right)?;
    let zero = builder.integer(ty, 0)?;
    let nonzero = builder.compare(Predicate::Ne, any_magnitude, zero)?;
    let false_ = builder.integer(left_nan.ty, 0)?;
    let left_number = builder.compare(Predicate::Eq, left_nan, false_)?;
    let numeric_left = builder.binary(Binary::And, ordered, nonzero)?;
    let numeric_left = builder.binary(Binary::And, numeric_left, left_number)?;
    let choose_left = builder.binary(Binary::Or, numeric_left, right_nan)?;
    Ok((nan, choose_left, quiet))
}

/// Negative encodings run backwards and nonnegative encodings run forwards.
fn key(builder: &mut Builder, bits: Value, sign: u128) -> Result<Value, &'static str> {
    let width = builder.integer(bits.ty, u128::from(bits.ty.bits() - 1))?;
    let sign = builder.integer(bits.ty, sign)?;
    let negative = builder.binary(Binary::Shr, bits, width)?;
    let mask = builder.binary(Binary::Or, negative, sign)?;
    builder.binary(Binary::Xor, bits, mask)
}
