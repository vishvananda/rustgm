//! Exact scalar extrema keep NaN selection separate from numeric ordering.
use crate::{
    literal::value::FloatBits,
    resolve::{body_origin::BodyOrigin, expansion::Report, model::DefId},
    sema::model::Declarations,
    support::bindings::SourceIntrinsic,
    types::{GenericArgs, Kind, Primitive, TypeId, callable::Convention, instance::Instance},
};

#[derive(Clone, Copy)]
pub(crate) struct Operation {
    primitive: Primitive,
    minimum: bool,
    number: bool,
}

pub(crate) fn operation(kind: SourceIntrinsic) -> Option<Operation> {
    let SourceIntrinsic::Declaration(identity) = kind else {
        return None;
    };
    named(identity.name())
}

pub(crate) fn named(name: &str) -> Option<Operation> {
    let (primitive, minimum, number) = match name {
        "minimumf16" => (Primitive::F16, true, false),
        "minimumf128" => (Primitive::F128, true, false),
        "maximumf16" => (Primitive::F16, false, false),
        "maximumf128" => (Primitive::F128, false, false),
        "minimum_number_nsz_f16" => (Primitive::F16, true, true),
        "minimum_number_nsz_f128" => (Primitive::F128, true, true),
        "maximum_number_nsz_f16" => (Primitive::F16, false, true),
        "maximum_number_nsz_f128" => (Primitive::F128, false, true),
        "minimumf32" => (Primitive::F32, true, false),
        "minimumf64" => (Primitive::F64, true, false),
        "maximumf32" => (Primitive::F32, false, false),
        "maximumf64" => (Primitive::F64, false, false),
        "minimum_number_nsz_f32" => (Primitive::F32, true, true),
        "minimum_number_nsz_f64" => (Primitive::F64, true, true),
        "maximum_number_nsz_f32" => (Primitive::F32, false, true),
        "maximum_number_nsz_f64" => (Primitive::F64, false, true),
        _ => return None,
    };
    Some(Operation {
        primitive,
        minimum,
        number,
    })
}

impl Operation {
    pub(crate) const fn ty(self) -> TypeId {
        TypeId::primitive(self.primitive)
    }

    pub(crate) const fn wide(self) -> bool {
        matches!(self.primitive, Primitive::F16 | Primitive::F128)
    }

    pub(crate) const fn minimum(self) -> bool {
        self.minimum
    }

    pub(crate) const fn ignores_one_nan(self) -> bool {
        self.number
    }

    pub(crate) fn format(self) -> Result<(u128, u128, u128), &'static str> {
        let (sign, infinity, quiet_nan) = match self.primitive {
            Primitive::F16 => (1 << 15, 0x7c00, 0x7e00),
            Primitive::F32 => (1 << 31, 0x7f80_0000, 0x7fc0_0000),
            Primitive::F64 => (1 << 63, 0x7ff0_0000_0000_0000, 0x7ff8_0000_0000_0000),
            Primitive::F128 => (1 << 127, 0x7fff_u128 << 112, 0x7fff8_u128 << 108),
            _ => return Err("source floating extremum has no exact binary format"),
        };
        Ok((sign, infinity, quiet_nan))
    }

    pub(crate) fn evaluate(
        self,
        left: FloatBits,
        right: FloatBits,
    ) -> Result<FloatBits, &'static str> {
        let format = self.format()?;
        let value = self.bits(left.bits(), right.bits(), format);
        let width_error = |_| "source floating extremum changed operand width";
        match (self.primitive, left, right) {
            (Primitive::F16, FloatBits::F16(_), FloatBits::F16(_)) => u16::try_from(value)
                .map(FloatBits::F16)
                .map_err(width_error),
            (Primitive::F32, FloatBits::F32(_), FloatBits::F32(_)) => u32::try_from(value)
                .map(FloatBits::F32)
                .map_err(width_error),
            (Primitive::F64, FloatBits::F64(_), FloatBits::F64(_)) => u64::try_from(value)
                .map(FloatBits::F64)
                .map_err(width_error),
            (Primitive::F128, FloatBits::F128 { .. }, FloatBits::F128 { .. }) => {
                Ok(FloatBits::from_quad(value))
            }
            _ => Err("source floating extremum lacks values at its exact precision"),
        }
    }

    fn bits(
        self,
        left: u128,
        right: u128,
        (sign, infinity, quiet_nan): (u128, u128, u128),
    ) -> u128 {
        let left_abs = left & (sign - 1);
        let right_abs = right & (sign - 1);
        match (left_abs > infinity, right_abs > infinity) {
            (true, false) if self.number => return right,
            (false, true) if self.number => return left,
            (false, false) => {}
            _ => return quiet_nan,
        }
        if left_abs == 0 && right_abs == 0 {
            return if self.number {
                right
            } else if self.minimum {
                left | right
            } else {
                left & right
            };
        }
        let mask = sign | (sign - 1);
        let key = |bits: u128| {
            if bits & sign == 0 {
                bits | sign
            } else {
                !bits & mask
            }
        };
        if (self.minimum && key(left) < key(right)) || (!self.minimum && key(left) > key(right)) {
            left
        } else {
            right
        }
    }
}

pub(crate) fn select(
    facts: &Declarations,
    report: &Report,
    instance: Instance,
    source: BodyOrigin,
) -> Result<Option<(DefId, Operation)>, &'static str> {
    let Some(Kind::FunctionItem {
        item,
        arguments,
        signature,
    }) = facts.types.kind(instance.ty())
    else {
        return Ok(None);
    };
    let definition = DefId(item.0);
    let Some(catalog) = facts.source_bindings.as_deref() else {
        return Ok(None);
    };
    let Some(operation) = catalog.intrinsic_kind(definition)?.and_then(operation) else {
        return Ok(None);
    };
    let Some((declaration, _, original)) = catalog.intrinsic_record(definition)? else {
        return Err("imported floating extremum requires its authenticated operation profile");
    };
    catalog.require_provider_report(report)?;
    crate::sema::header_attributes::charge_source_contract_query(facts, 16)
        .map_err(|_| "source floating extremum exceeds checked selection work")?;
    let actual = facts
        .declaration_header(definition)?
        .ok_or("floating extremum lost its actual declaration")?;
    if source.source().is_none()
        || declaration.parent.is_some()
        || actual.declaration.source() != Some(declaration.origin)
        || actual.signature != original
        || signature != original
        || arguments != GenericArgs::EMPTY
        || !facts.is_const_function(definition)
        || !super::intrinsic_contracts::opened_signature_matches(
            &facts.types,
            signature,
            &[operation.ty(); 2],
            operation.ty(),
            false,
            Convention::RUST,
        )
    {
        return Err("floating extremum changed its actual safe const signature or source owner");
    }
    Ok(Some((definition, operation)))
}
