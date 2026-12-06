//! The portable SIMD intrinsics bind their real source declarations; an
//! instance carries the closed types its call passes and returns. Which
//! vector shapes an operation accepts is decided where it is lowered or
//! evaluated, as rustc decides it at monomorphization.
use super::Catalog;
use crate::{
    resolve::{body_origin::BodyOrigin, model::DefId},
    sema::model::{Cast, Declarations},
    support::bindings::SourceIntrinsic,
    types::{
        Kind, Primitive, TypeId, aggregate::SimdShape, callable::Convention, instance::Instance,
        length::Length,
    },
};

use super::bit_counts::Effect;

mod addresses;
mod math;
mod reduction;
pub(crate) use addresses::{AddressLanes, AddressOperation};
pub(crate) use math::FloatLaneMath;
pub(crate) use reduction::LaneReduction;

pub(crate) const SIMD_VECTOR_REQUIRED: &str = "invalid monomorphization of a SIMD intrinsic: expected a SIMD vector type, found a non-SIMD type";
pub(crate) const SIMD_RETURN_LENGTH: &str =
    "invalid monomorphization of a SIMD intrinsic: expected a return type with the input's length";
pub(crate) const SHUFFLE_INDEX: &str =
    "invalid monomorphization of simd_shuffle: the index must be a SIMD vector of `u32`";
pub(crate) const SHUFFLE_BOUND: &str =
    "invalid monomorphization of simd_shuffle: a shuffle index is out of bounds";
pub(crate) const SHUFFLE_CONSTANT: &str =
    "3rd argument of `simd_shuffle` is required to be a `const` item";
const SELECT_MASK: &str =
    "invalid monomorphization of simd_select: expected an integer mask vector";

#[derive(Clone, Copy)]
pub(crate) enum BitmaskCarrier {
    Integer,
    Bytes,
}

pub(crate) fn bitmask_carrier(
    types: &crate::types::Store,
    mask: TypeId,
    lanes: u64,
    allow_signed: bool,
) -> Result<Option<BitmaskCarrier>, &'static str> {
    let width = lanes.max(8).checked_next_power_of_two();
    let carrier = match types.kind(mask) {
        Some(Kind::Primitive(primitive))
            if !matches!(primitive, Primitive::Usize | Primitive::Isize) =>
        {
            primitive
                .integer()
                .filter(|&(signed, bits)| {
                    (!signed || allow_signed) && Some(u64::from(bits)) == width
                })
                .map(|_| BitmaskCarrier::Integer)
        }
        Some(Kind::Array { element, .. } | Kind::ArrayTerm { element, .. })
            if element == TypeId::primitive(Primitive::U8)
                && Length::of(types, mask)?.known() == Some(lanes.div_ceil(8)) =>
        {
            Some(BitmaskCarrier::Bytes)
        }
        _ => None,
    };
    Ok(carrier)
}

pub(crate) fn checked_lane_index(bits: u128, count: u64) -> Result<u64, &'static str> {
    u64::try_from(bits)
        .ok()
        .filter(|lane| *lane < count)
        .ok_or("invalid monomorphization of a SIMD lane access: index is out of bounds")
}

/// The SIMD intrinsics with a typed runtime lowering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SimdOperation {
    FloatMath(FloatLaneMath),
    Add,
    Sub,
    Mul,
    Divide { remainder: bool },
    Saturate { subtract: bool },
    Shift { right: bool },
    Funnel { right: bool },
    CarrylessProduct,
    Neg,
    Abs,
    Cast { saturating: bool },
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    Xor,
    Bits(Effect),
    Bitmask,
    Reduce { all: bool },
    ReduceLanes(LaneReduction),
    Select,
    SelectBitmask,
    MaskedMemory { store: bool },
    Addresses(AddressOperation),
    Shuffle,
    Splat,
    Extract { immediate: bool },
    Insert { immediate: bool },
}
impl SimdOperation {
    pub(crate) fn of(kind: SourceIntrinsic) -> Option<Self> {
        let SourceIntrinsic::Declaration(identity) = kind else {
            return None;
        };
        Some(match identity.name() {
            "simd_add" => Self::Add,
            "simd_sub" => Self::Sub,
            "simd_mul" => Self::Mul,
            "simd_div" => Self::Divide { remainder: false },
            "simd_rem" => Self::Divide { remainder: true },
            "simd_saturating_add" => Self::Saturate { subtract: false },
            "simd_saturating_sub" => Self::Saturate { subtract: true },
            "simd_shl" => Self::Shift { right: false },
            "simd_shr" => Self::Shift { right: true },
            "simd_funnel_shl" => Self::Funnel { right: false },
            "simd_funnel_shr" => Self::Funnel { right: true },
            "simd_carryless_mul" => Self::CarrylessProduct,
            "simd_neg" => Self::Neg,
            "simd_fabs" => Self::Abs,
            "simd_ceil" => Self::FloatMath(FloatLaneMath::Ceil),
            "simd_floor" => Self::FloatMath(FloatLaneMath::Floor),
            "simd_round" => Self::FloatMath(FloatLaneMath::Round),
            "simd_round_ties_even" => Self::FloatMath(FloatLaneMath::RoundTiesEven),
            "simd_trunc" => Self::FloatMath(FloatLaneMath::Trunc),
            "simd_fsqrt" => Self::FloatMath(FloatLaneMath::Sqrt),
            "simd_fsin" => Self::FloatMath(FloatLaneMath::Sin),
            "simd_fcos" => Self::FloatMath(FloatLaneMath::Cos),
            "simd_fexp" => Self::FloatMath(FloatLaneMath::Exp),
            "simd_fexp2" => Self::FloatMath(FloatLaneMath::Exp2),
            "simd_flog" => Self::FloatMath(FloatLaneMath::Ln),
            "simd_flog2" => Self::FloatMath(FloatLaneMath::Log2),
            "simd_flog10" => Self::FloatMath(FloatLaneMath::Log10),
            "simd_fma" | "simd_relaxed_fma" => Self::FloatMath(FloatLaneMath::Fma),
            "simd_minimum_number_nsz" => {
                Self::FloatMath(FloatLaneMath::NumberExtremum { minimum: true })
            }
            "simd_maximum_number_nsz" => {
                Self::FloatMath(FloatLaneMath::NumberExtremum { minimum: false })
            }
            "simd_as" => Self::Cast { saturating: true },
            "simd_cast" => Self::Cast { saturating: false },
            "simd_eq" => Self::Eq,
            "simd_ne" => Self::Ne,
            "simd_lt" => Self::Lt,
            "simd_le" => Self::Le,
            "simd_gt" => Self::Gt,
            "simd_ge" => Self::Ge,
            "simd_and" => Self::And,
            "simd_or" => Self::Or,
            "simd_xor" => Self::Xor,
            "simd_bswap" => Self::Bits(Effect::SwappedBytes),
            "simd_bitreverse" => Self::Bits(Effect::ReversedBits),
            "simd_ctlz" => Self::Bits(Effect::LeadingZeros),
            "simd_ctpop" => Self::Bits(Effect::Ones),
            "simd_cttz" => Self::Bits(Effect::TrailingZeros),
            "simd_bitmask" => Self::Bitmask,
            "simd_reduce_all" => Self::Reduce { all: true },
            "simd_reduce_any" => Self::Reduce { all: false },
            "simd_reduce_add_ordered" => Self::ReduceLanes(LaneReduction::Add { ordered: true }),
            "simd_reduce_add_unordered" => Self::ReduceLanes(LaneReduction::Add { ordered: false }),
            "simd_reduce_mul_ordered" => Self::ReduceLanes(LaneReduction::Mul { ordered: true }),
            "simd_reduce_mul_unordered" => Self::ReduceLanes(LaneReduction::Mul { ordered: false }),
            "simd_reduce_min" => Self::ReduceLanes(LaneReduction::Min),
            "simd_reduce_max" => Self::ReduceLanes(LaneReduction::Max),
            "simd_reduce_and" => Self::ReduceLanes(LaneReduction::And),
            "simd_reduce_or" => Self::ReduceLanes(LaneReduction::Or),
            "simd_reduce_xor" => Self::ReduceLanes(LaneReduction::Xor),
            "simd_select" => Self::Select,
            "simd_select_bitmask" => Self::SelectBitmask,
            "simd_gather" => Self::MaskedMemory { store: false },
            "simd_scatter" => Self::MaskedMemory { store: true },
            "simd_arith_offset" => Self::Addresses(AddressOperation::Offset),
            "simd_cast_ptr" => Self::Addresses(AddressOperation::Cast),
            "simd_expose_provenance" => Self::Addresses(AddressOperation::Expose),
            "simd_with_exposed_provenance" => Self::Addresses(AddressOperation::Recover),
            "simd_shuffle" => Self::Shuffle,
            "simd_splat" => Self::Splat,
            "simd_extract" => Self::Extract { immediate: true },
            "simd_extract_dyn" => Self::Extract { immediate: false },
            "simd_insert" => Self::Insert { immediate: true },
            "simd_insert_dyn" => Self::Insert { immediate: false },
            _ => return None,
        })
    }
    /// The number of values the declaration takes.
    const fn arity(self) -> usize {
        match self {
            Self::FloatMath(operation) => operation.arity(),
            Self::Addresses(operation) => operation.arity(),
            Self::ReduceLanes(operation) => 1 + operation.seeded() as usize,
            Self::Bitmask
            | Self::Bits(_)
            | Self::Neg
            | Self::Abs
            | Self::Cast { .. }
            | Self::Reduce { .. }
            | Self::Splat => 1,
            Self::Add
            | Self::Sub
            | Self::Mul
            | Self::Divide { .. }
            | Self::Saturate { .. }
            | Self::Shift { .. }
            | Self::CarrylessProduct
            | Self::Eq
            | Self::Ne
            | Self::Lt
            | Self::Le
            | Self::Gt
            | Self::Ge
            | Self::And
            | Self::Or
            | Self::Xor
            | Self::Extract { .. } => 2,
            Self::Select
            | Self::Funnel { .. }
            | Self::SelectBitmask
            | Self::MaskedMemory { .. }
            | Self::Shuffle
            | Self::Insert { .. } => 3,
        }
    }
    pub(crate) const fn lane_index_constant(self) -> Option<&'static str> {
        match self {
            Self::Extract { immediate: true } => {
                Some("2nd argument of `simd_extract` is required to be a `const` item")
            }
            Self::Insert { immediate: true } => {
                Some("2nd argument of `simd_insert` is required to be a `const` item")
            }
            _ => None,
        }
    }
    pub(crate) const fn arithmetic(self) -> Option<crate::lex::token::Punctuation> {
        use crate::lex::token::Punctuation;
        match self {
            Self::Add | Self::Saturate { subtract: false } => Some(Punctuation::Plus),
            Self::Sub | Self::Saturate { subtract: true } => Some(Punctuation::Minus),
            Self::Mul => Some(Punctuation::Star),
            Self::Divide { remainder: false } => Some(Punctuation::Slash),
            Self::Divide { remainder: true } => Some(Punctuation::Percent),
            Self::Shift { right: false } => Some(Punctuation::ShiftLeft),
            Self::Shift { right: true } => Some(Punctuation::ShiftRight),
            _ => None,
        }
    }

    pub(crate) const fn bitwise(self) -> Option<crate::lex::token::Punctuation> {
        use crate::lex::token::Punctuation;
        match self {
            Self::And => Some(Punctuation::And),
            Self::Or => Some(Punctuation::Or),
            Self::Xor => Some(Punctuation::Caret),
            _ => None,
        }
    }

    pub(crate) const fn comparison(self) -> Option<crate::lex::token::Punctuation> {
        use crate::lex::token::Punctuation;
        match self {
            Self::Eq => Some(Punctuation::EqualEqual),
            Self::Ne => Some(Punctuation::BangEqual),
            Self::Lt => Some(Punctuation::Less),
            Self::Le => Some(Punctuation::LessEqual),
            Self::Gt => Some(Punctuation::Greater),
            Self::Ge => Some(Punctuation::GreaterEqual),
            _ => None,
        }
    }

    pub(crate) const fn const_executable(self) -> bool {
        if let Self::ReduceLanes(reduction) = self {
            return reduction.const_executable();
        }
        if let Self::FloatMath(operation) = self {
            return operation.const_executable();
        }
        if let Self::Addresses(operation) = self {
            return !matches!(operation, AddressOperation::Expose);
        }
        matches!(
            self,
            Self::Neg
                | Self::Abs
                | Self::Cast { .. }
                | Self::Splat
                | Self::Bits(_)
                | Self::Bitmask
                | Self::Select
                | Self::SelectBitmask
                | Self::Funnel { .. }
                | Self::MaskedMemory { .. }
                | Self::Shuffle
                | Self::Reduce { .. }
                | Self::Extract { .. }
                | Self::Insert { .. }
        ) || self.arithmetic().is_some()
            || self.bitwise().is_some()
            || self.comparison().is_some()
    }
}

/// One closed instance of a validated SIMD declaration.
#[derive(Clone, Copy)]
pub(crate) struct SimdSelection {
    pub definition: DefId,
    pub operation: SimdOperation,
    inputs: [TypeId; 3],
    pub output: TypeId,
}
impl SimdSelection {
    /// The value types of the call, in source order.
    pub(crate) fn inputs(&self) -> &[TypeId] {
        &self.inputs[..self.operation.arity()]
    }

    pub(crate) fn integer_lanes(
        &self,
        facts: &Declarations,
    ) -> Result<(TypeId, u16, u64), &'static str> {
        let SimdShape::Ready { lane, count } =
            facts.aggregates.simd_shape(&facts.types, self.inputs[0])?
        else {
            return Err(SIMD_VECTOR_REQUIRED);
        };
        let Some((_, bits)) = facts.types.kind(lane).and_then(|kind| match kind {
            Kind::Primitive(primitive) => primitive.integer(),
            _ => None,
        }) else {
            return Err(
                "invalid monomorphization of a SIMD intrinsic: unsupported operation on a vector of non-integer elements",
            );
        };
        Ok((lane, bits, count))
    }

    pub(crate) fn selection_lanes(
        &self,
        facts: &Declarations,
    ) -> Result<(TypeId, u16, u64), &'static str> {
        let (mask, lane, count) = self.selection_data(facts)?;
        let SimdShape::Ready {
            lane: mask,
            count: masks,
        } = facts.aggregates.simd_shape(&facts.types, mask)?
        else {
            return Err(SIMD_VECTOR_REQUIRED);
        };
        if count != masks {
            return Err(
                "invalid monomorphization of simd_select: the mask and input vectors must have the same length",
            );
        }
        let Some(Kind::Primitive(primitive)) = facts.types.kind(mask) else {
            return Err(SELECT_MASK);
        };
        let (_, bits) = primitive.integer().ok_or(SELECT_MASK)?;
        Ok((lane, bits, count))
    }

    pub(crate) fn selection_data(
        &self,
        facts: &Declarations,
    ) -> Result<(TypeId, TypeId, u64), &'static str> {
        let [mask, yes, no] = *self.inputs() else {
            return Err("source SIMD selection lost its mask or inputs");
        };
        if yes != self.output || no != self.output {
            return Err("source SIMD selection requires one vector type for its inputs and result");
        }
        let SimdShape::Ready { lane, count } = facts.aggregates.simd_shape(&facts.types, yes)?
        else {
            return Err(SIMD_VECTOR_REQUIRED);
        };
        Ok((mask, lane, count))
    }

    pub(crate) fn shuffle_lanes(
        &self,
        facts: &Declarations,
    ) -> Result<(TypeId, u64, u64), &'static str> {
        let [first, second, index] = *self.inputs() else {
            return Err("source simd_shuffle lost its index");
        };
        if first != second {
            return Err("source simd_shuffle requires one vector type for both inputs");
        }
        let shape = |ty, not_simd| match facts.aggregates.simd_shape(&facts.types, ty)? {
            SimdShape::NotSimd => Err(not_simd),
            SimdShape::Pending => Err("source SIMD intrinsic requires a closed vector type"),
            SimdShape::Ready { lane, count } => Ok((lane, count)),
        };
        let (element, inputs) = shape(first, SIMD_VECTOR_REQUIRED)?;
        let (index_element, indices) = shape(index, SHUFFLE_INDEX)?;
        if index_element != TypeId::primitive(Primitive::U32) {
            return Err(SHUFFLE_INDEX);
        }
        let (output_element, outputs) = shape(self.output, SIMD_VECTOR_REQUIRED)?;
        if outputs != indices {
            return Err(SIMD_RETURN_LENGTH);
        }
        if output_element != element {
            return Err(
                "invalid monomorphization of simd_shuffle: expected the input's element type in the return type",
            );
        }
        Ok((element, inputs, outputs))
    }

    pub(crate) fn accessed_lanes(
        &self,
        facts: &Declarations,
    ) -> Result<(TypeId, u64), &'static str> {
        let [vector, index, rest @ ..] = self.inputs() else {
            return Err("source SIMD lane access lost its index");
        };
        if *index != TypeId::primitive(Primitive::U32) {
            return Err("source SIMD lane access requires a u32 index");
        }
        let SimdShape::Ready { lane, count } =
            facts.aggregates.simd_shape(&facts.types, *vector)?
        else {
            return Err(SIMD_VECTOR_REQUIRED);
        };
        match (self.operation, rest) {
            (SimdOperation::Extract { .. }, []) if self.output == lane => Ok((lane, count)),
            (SimdOperation::Insert { .. }, [value]) if *value == lane && self.output == *vector => {
                Ok((lane, count))
            }
            (SimdOperation::Extract { .. }, _) => Err(
                "invalid monomorphization of simd_extract: expected the vector element as the return type",
            ),
            _ => Err(
                "invalid monomorphization of simd_insert: expected the vector element as the inserted value",
            ),
        }
    }

    pub(crate) fn arithmetic_lanes(
        &self,
        facts: &Declarations,
    ) -> Result<(TypeId, Primitive, u64), &'static str> {
        if self.inputs().iter().any(|&input| input != self.output) {
            return Err(
                "source SIMD arithmetic requires one vector type for both operands and the result",
            );
        }
        let SimdShape::Ready { lane, count } =
            facts.aggregates.simd_shape(&facts.types, self.output)?
        else {
            return Err("invalid monomorphization of SIMD arithmetic: expected a SIMD vector type");
        };
        match facts.types.kind(lane) {
            kind if self.operation == SimdOperation::Abs
                && !matches!(kind, Some(Kind::Primitive(primitive)) if primitive.is_float()) =>
            {
                Err("invalid monomorphization of simd_fabs: expected floating-point elements")
            }
            kind if matches!(self.operation, SimdOperation::FloatMath(_))
                && !matches!(kind, Some(Kind::Primitive(primitive)) if primitive.is_float()) =>
            {
                Err(
                    "invalid monomorphization of SIMD float operation: expected floating-point elements",
                )
            }
            kind if matches!(self.operation, SimdOperation::Bits(_))
                && !matches!(kind, Some(Kind::Primitive(primitive)) if primitive.integer().is_some()) =>
            {
                Err("invalid monomorphization of SIMD bit operation: expected integer elements")
            }
            kind if matches!(self.operation, SimdOperation::Saturate { .. })
                && !matches!(kind, Some(Kind::Primitive(primitive)) if primitive.integer().is_some()) =>
            {
                Err(
                    "invalid monomorphization of saturating SIMD arithmetic: expected integer elements",
                )
            }
            kind if matches!(
                self.operation,
                SimdOperation::Shift { .. }
                    | SimdOperation::Funnel { .. }
                    | SimdOperation::CarrylessProduct
            ) && !matches!(kind, Some(Kind::Primitive(primitive)) if primitive.integer().is_some()) =>
            {
                Err("invalid monomorphization of SIMD integer operation: expected integer elements")
            }
            Some(Kind::Primitive(primitive))
                if self.operation == SimdOperation::Neg
                    && !primitive.is_float()
                    && primitive.integer().is_none_or(|(signed, _)| !signed) =>
            {
                Err(
                    "invalid monomorphization of simd_neg: expected signed integer or floating-point elements",
                )
            }
            Some(Kind::Primitive(primitive))
                if primitive.integer().is_some() || primitive.is_float() =>
            {
                Ok((lane, primitive, count))
            }
            _ => Err(
                "invalid monomorphization of SIMD arithmetic: expected integer or floating-point elements",
            ),
        }
    }
    pub(crate) fn comparison_lanes(
        &self,
        facts: &Declarations,
    ) -> Result<(TypeId, Primitive, u16, u64), &'static str> {
        let [left, right] = *self.inputs() else {
            return Err("source SIMD comparison requires two operands");
        };
        if left != right {
            return Err("source SIMD comparison requires one vector type for both operands");
        }
        let shape = |ty| facts.aggregates.simd_shape(&facts.types, ty);
        let (
            SimdShape::Ready { lane, count },
            SimdShape::Ready {
                lane: mask,
                count: mask_count,
            },
        ) = (shape(left)?, shape(self.output)?)
        else {
            return Err(SIMD_VECTOR_REQUIRED);
        };
        if count != mask_count {
            return Err(SIMD_RETURN_LENGTH);
        }
        let bits = match facts.types.kind(mask) {
            Some(Kind::Primitive(primitive)) => primitive.integer().map(|(_, bits)| bits),
            _ => None,
        }
        .ok_or("invalid monomorphization of a SIMD intrinsic: expected a return type with integer elements")?;
        match facts.types.kind(lane) {
            Some(Kind::Primitive(primitive))
                if primitive.integer().is_some() || primitive.is_float() =>
            {
                Ok((lane, primitive, bits, count))
            }
            _ => Err(
                "invalid monomorphization of SIMD comparison: expected integer or floating-point elements",
            ),
        }
    }
    /// Whether a body call's opened signature is this instance's.
    pub(crate) fn opened_signature_matches(
        &self,
        store: &crate::types::Store,
        signature: TypeId,
    ) -> bool {
        super::intrinsic_contracts::opened_signature_matches(
            store,
            signature,
            self.inputs(),
            self.output,
            true,
            Convention::RUST,
        )
    }
}

impl Catalog {
    /// The closed instance of a reached SIMD declaration, or `None` for any
    /// other callable.
    pub(crate) fn simd_selection(
        &self,
        facts: &Declarations,
        instance: Instance,
        origin: BodyOrigin,
    ) -> Result<Option<SimdSelection>, &'static str> {
        let Some(Kind::FunctionItem {
            item, signature, ..
        }) = facts.types.kind(instance.ty())
        else {
            return Ok(None);
        };
        let definition = DefId(item.0);
        let Some(operation) = self.validate_simd_origin(facts, definition, origin)? else {
            return Ok(None);
        };
        let Some(Kind::Function {
            bound_regions: 0,
            parameters,
            result,
            unsafe_: true,
            convention: Convention::RUST,
        }) = facts.types.kind(signature)
        else {
            return Err("source SIMD intrinsic changed its unsafe Rust signature");
        };
        let parameters = facts
            .types
            .list(parameters)
            .ok_or("source SIMD intrinsic has invalid inputs")?;
        if parameters.len() != operation.arity() {
            return Err("source SIMD intrinsic changed its input count");
        }
        let mut roots = [TypeId::UNIT; 4];
        roots[..parameters.len()].copy_from_slice(parameters);
        roots[3] = result;
        let opened = super::intrinsic_contracts::item_roots(&facts.types, roots, |work| {
            crate::sema::header_attributes::charge_source_contract_query(facts, work)
                .map_err(|_| "source SIMD intrinsic opening work exhausted")
        })?
        .ok_or("source SIMD intrinsic has no canonical caller roots")?;
        if opened != roots
            || roots
                .iter()
                .any(|&ty| facts.types.contains_parameters(ty) != Some(false))
        {
            return Err("source SIMD intrinsic execution requires closed types");
        }
        let mut inputs = [TypeId::UNIT; 3];
        inputs[..parameters.len()].copy_from_slice(parameters);
        if matches!(operation, SimdOperation::Reduce { .. })
            && result != TypeId::primitive(Primitive::Bool)
        {
            return Err("source SIMD mask reduction changed its bool result");
        }
        Ok(Some(SimdSelection {
            definition,
            operation,
            inputs,
            output: result,
        }))
    }
    fn validate_simd_origin(
        &self,
        facts: &Declarations,
        definition: DefId,
        origin: BodyOrigin,
    ) -> Result<Option<SimdOperation>, &'static str> {
        if let Some((declaration, kind, original)) = self.intrinsic_record(definition)? {
            let Some(operation) = SimdOperation::of(kind) else {
                return Ok(None);
            };
            crate::sema::header_attributes::charge_source_contract_query(facts, 16)
                .map_err(|_| "source SIMD selection work budget exhausted")?;
            if origin.source().is_none()
                || matches!(self.bindings, super::binding_views::Bindings::Imported(_))
            {
                return Err(
                    "source SIMD intrinsic provenance requires its wider transport profile",
                );
            }
            let function = facts
                .function_indices
                .get(&definition)
                .and_then(|&index| facts.functions.get(index))
                .ok_or("source SIMD intrinsic requires its completed actual function")?;
            if declaration.parent.is_some()
                || function.definition != definition
                || function.node != declaration.origin
                || function.signature != original
                || function.body.is_some()
                || facts.is_const_function(definition) != operation.const_executable()
            {
                return Err(
                    "source SIMD intrinsic requires its own bodyless declaration with matching constness",
                );
            }
            return Ok(Some(operation));
        }
        let Some(imported) = self.imported_declared_intrinsic(definition) else {
            return Ok(None);
        };
        let Some(operation) = SimdOperation::of(imported.kind) else {
            return Ok(None);
        };
        crate::sema::header_attributes::charge_source_contract_query(facts, 16)
            .map_err(|_| "source SIMD selection work budget exhausted")?;
        let actual = facts
            .declaration_header(definition)?
            .ok_or("imported SIMD intrinsic lost its canonical declaration")?;
        if actual.declaration != imported.origin
            || actual.signature != imported.signature
            || actual.body.is_some()
            || facts.is_const_function(definition) != operation.const_executable()
        {
            return Err("imported SIMD intrinsic changed its canonical declaration");
        }
        Ok(Some(operation))
    }
}

#[derive(Clone, Copy)]
pub(crate) struct LaneConversion {
    pub(crate) source: Primitive,
    pub(crate) target: Primitive,
    pub(crate) kind: Cast,
    pub(crate) count: u64,
}

impl SimdSelection {
    pub(crate) fn conversion_lanes(
        &self,
        facts: &Declarations,
    ) -> Result<LaneConversion, &'static str> {
        let shape = |ty| facts.aggregates.simd_shape(&facts.types, ty);
        let (
            SimdShape::Ready {
                lane: source,
                count,
            },
            SimdShape::Ready {
                lane: target,
                count: result_count,
            },
        ) = (shape(self.inputs[0])?, shape(self.output)?)
        else {
            return Err(SIMD_VECTOR_REQUIRED);
        };
        if count != result_count {
            return Err(SIMD_RETURN_LENGTH);
        }
        let source = numeric_primitive(facts, source)?;
        let target = numeric_primitive(facts, target)?;
        let kind = crate::sema::scalar::cast(source, target)
            .ok_or("SIMD lanes have no numeric conversion")?;
        Ok(LaneConversion {
            source,
            target,
            kind,
            count,
        })
    }
}

fn numeric_primitive(facts: &Declarations, lane: TypeId) -> Result<Primitive, &'static str> {
    match facts.types.kind(lane) {
        Some(Kind::Primitive(primitive))
            if primitive.integer().is_some() || primitive.is_float() =>
        {
            Ok(primitive)
        }
        _ => Err(
            "invalid monomorphization of a SIMD cast: expected integer or floating-point elements",
        ),
    }
}

#[derive(Clone, Copy)]
pub(crate) struct LaneMemory {
    pub(crate) value: TypeId,
    pub(crate) pointer: TypeId,
    pub(crate) mask: TypeId,
    pub(crate) mask_bits: u16,
    pub(crate) count: u64,
}

impl SimdSelection {
    pub(crate) fn masked_memory_lanes(
        &self,
        facts: &Declarations,
        store: bool,
    ) -> Result<LaneMemory, &'static str> {
        let [values, pointers, masks] = *self.inputs() else {
            return Err("masked SIMD memory requires values, pointers and a mask");
        };
        if self.output != if store { TypeId::UNIT } else { values } {
            return Err("masked SIMD memory result differs from its operation");
        }
        let lanes = |ty| match facts.aggregates.simd_shape(&facts.types, ty)? {
            SimdShape::Ready { lane, count } => Ok((lane, count)),
            SimdShape::NotSimd | SimdShape::Pending => Err(SIMD_VECTOR_REQUIRED),
        };
        let (value, count) = lanes(values)?;
        let (pointer, addresses) = lanes(pointers)?;
        let (mask, flags) = lanes(masks)?;
        if addresses != count || flags != count {
            return Err("masked SIMD memory operands must have the same number of lanes");
        }
        if !matches!(facts.types.kind(pointer), Some(Kind::Pointer { mutable, pointee })
            if pointee == value && (!store || mutable))
        {
            return Err("masked SIMD memory expected pointers to the value lane type");
        }
        let Some(Kind::Primitive(primitive)) = facts.types.kind(mask) else {
            return Err("masked SIMD memory expected an integer mask");
        };
        let (_, mask_bits) = primitive
            .integer()
            .ok_or("masked SIMD memory expected an integer mask")?;
        Ok(LaneMemory {
            value,
            pointer,
            mask,
            mask_bits,
            count,
        })
    }
}
