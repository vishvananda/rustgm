//! Typed x86 requirements from pinned rustc88d9e12; preserve NOTICE.
use crate::support::{cpu_features::Gate, retained::Growth};
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub(crate) struct FeatureSet(u128);
#[derive(Clone, Copy)]
struct Feature(u8);
struct Specification {
    name: &'static str,
    gate: Option<Gate>,
    implies: &'static [u8],
}
const _: [(); 128 - FEATURES.len()] = [(); 128 - FEATURES.len()];
impl Specification {
    const fn new(name: &'static str, gate: Option<Gate>, implies: &'static [u8]) -> Self {
        Self {
            name,
            gate,
            implies,
        }
    }
}
static FEATURES: &[Specification] = &[
    Specification::new("adx", None, &[]),
    Specification::new("aes", None, &[61]),
    Specification::new("amx-avx512", Some(Gate::Amx), &[10]),
    Specification::new("amx-bf16", Some(Gate::Amx), &[10]),
    Specification::new("amx-complex", Some(Gate::Amx), &[10]),
    Specification::new("amx-fp16", Some(Gate::Amx), &[10]),
    Specification::new("amx-fp8", Some(Gate::Amx), &[10]),
    Specification::new("amx-int8", Some(Gate::Amx), &[10]),
    Specification::new("amx-movrs", Some(Gate::Amx), &[10]),
    Specification::new("amx-tf32", Some(Gate::Amx), &[10]),
    Specification::new("amx-tile", Some(Gate::Amx), &[]),
    Specification::new("apxf", Some(Gate::Apx), &[]),
    Specification::new("avx", None, &[64]),
    Specification::new(
        "avx10.1",
        Some(Gate::Avx10),
        &[16, 17, 18, 19, 20, 21, 22, 23, 24, 25, 26, 27, 29],
    ),
    Specification::new("avx10.2", Some(Gate::Avx10), &[13, 32, 34, 33]),
    Specification::new("avx2", None, &[12]),
    Specification::new("avx512bf16", None, &[18]),
    Specification::new("avx512bitalg", None, &[18]),
    Specification::new("avx512bw", None, &[21]),
    Specification::new("avx512cd", None, &[21]),
    Specification::new("avx512dq", None, &[21]),
    Specification::new("avx512f", None, &[15, 41, 40]),
    Specification::new("avx512fp16", None, &[18]),
    Specification::new("avx512ifma", None, &[21]),
    Specification::new("avx512vbmi", None, &[18]),
    Specification::new("avx512vbmi2", None, &[18]),
    Specification::new("avx512vl", None, &[21]),
    Specification::new("avx512vnni", None, &[21]),
    Specification::new("avx512vp2intersect", None, &[21]),
    Specification::new("avx512vpopcntdq", None, &[21]),
    Specification::new("avxifma", None, &[15]),
    Specification::new("avxneconvert", None, &[15]),
    Specification::new("avxvnni", None, &[15]),
    Specification::new("avxvnniint16", None, &[15]),
    Specification::new("avxvnniint8", None, &[15]),
    Specification::new("bmi1", None, &[]),
    Specification::new("bmi2", None, &[]),
    Specification::new("clflushopt", Some(Gate::Clflushopt), &[]),
    Specification::new("cmpxchg16b", None, &[]),
    Specification::new("ermsb", Some(Gate::Ermsb), &[]),
    Specification::new("f16c", None, &[12]),
    Specification::new("fma", None, &[12]),
    Specification::new("fma4", Some(Gate::Fma4), &[12, 65]),
    Specification::new("fxsr", None, &[]),
    Specification::new("gfni", None, &[61]),
    Specification::new("kl", None, &[61]),
    Specification::new("lahfsahf", Some(Gate::Lahfsahf), &[]),
    Specification::new("lzcnt", None, &[]),
    Specification::new("movbe", None, &[]),
    Specification::new("movrs", Some(Gate::Movrs), &[]),
    Specification::new("pclmulqdq", None, &[61]),
    Specification::new("popcnt", None, &[]),
    Specification::new("prfchw", Some(Gate::Prfchw), &[]),
    Specification::new("rdrand", None, &[]),
    Specification::new("rdseed", None, &[]),
    Specification::new("rtm", Some(Gate::Rtm), &[]),
    Specification::new("sha", None, &[61]),
    Specification::new("sha512", None, &[15]),
    Specification::new("sm3", None, &[12]),
    Specification::new("sm4", None, &[15]),
    Specification::new("sse", None, &[]),
    Specification::new("sse2", None, &[60]),
    Specification::new("sse3", None, &[61]),
    Specification::new("sse4.1", None, &[66]),
    Specification::new("sse4.2", None, &[63]),
    Specification::new("sse4a", None, &[62]),
    Specification::new("ssse3", None, &[62]),
    Specification::new("tbm", None, &[]),
    Specification::new("vaes", None, &[15, 1]),
    Specification::new("vpclmulqdq", None, &[12, 50]),
    Specification::new("widekl", None, &[45]),
    Specification::new("x87", Some(Gate::X87), &[]),
    Specification::new("xop", Some(Gate::Xop), &[42, 12, 65]),
    Specification::new("xsave", None, &[]),
    Specification::new("xsavec", None, &[73]),
    Specification::new("xsaveopt", None, &[73]),
    Specification::new("xsaves", None, &[73]),
];
impl FeatureSet {
    /// Build only a transient view; cfg remains the sole target baseline owner.
    pub(crate) fn target_baseline<E>(
        mut pay: impl FnMut(Growth) -> Result<(), E>,
        error: impl Fn(&'static str) -> E,
    ) -> Result<Self, E> {
        let mut result = Self::default();
        for name in crate::resolve::package::Package::target_features() {
            result.insert(name, &mut pay, |_| Ok(false), &error)?;
        }
        Ok(result)
    }
    pub(crate) fn supports_xmm(self) -> bool {
        self.contains_named("sse")
    }
    /// `ymm_reg` operands need `avx`, as in rustc's x86 register table.
    pub(crate) fn supports_ymm(self) -> bool {
        self.contains_named("avx")
    }
    /// `zmm_reg` and `kreg` operands need `avx512f`, as in rustc's x86
    /// register table.
    pub(crate) fn supports_zmm(self) -> bool {
        self.contains_named("avx512f")
    }
    /// A 32- or 64-bit `kreg` operand also needs `avx512bw`.
    pub(crate) fn supports_wide_masks(self) -> bool {
        self.contains_named("avx512bw")
    }
    pub(super) fn supports_prefetch_write(self) -> bool {
        self.contains_named("prfchw")
    }
    fn contains_named(self, name: &str) -> bool {
        named(name).is_some_and(|feature| self.0 & (1_u128 << feature.0) != 0)
    }
    /// An imported asm body may use the consumer's baseline plus its owner's
    /// imported closure, rustc's rule for a target-feature function's body.
    pub(crate) fn admit_imported_vector(
        self,
        imported: Self,
        register: crate::syntax::assembly::Register,
    ) -> Result<(), &'static str> {
        use crate::syntax::assembly::Register;
        let available = self.union(imported);
        let (supported, error) = match register {
            Register::Xmm => (
                available.supports_xmm(),
                "assembly register class requires the sse target feature",
            ),
            Register::Ymm => (
                available.supports_ymm(),
                "assembly register class requires the avx target feature",
            ),
            Register::Zmm => (
                available.supports_zmm(),
                "assembly register class requires the avx512f target feature",
            ),
            _ => return Err("imported vector has an unsupported assembly register class"),
        };
        if supported { Ok(()) } else { Err(error) }
    }
    pub(crate) fn admit_imported_mask(self, imported: Self, bytes: u8) -> Result<(), &'static str> {
        let available = self.union(imported);
        if !available.supports_zmm() {
            return Err("assembly register class requires the avx512f target feature");
        }
        if bytes >= 4 && !available.supports_wide_masks() {
            return Err(
                "assembly kreg operand of 32 or 64 bits requires the avx512bw target feature",
            );
        }
        Ok(())
    }
    /// The explicitly named features in table order, which is strictly
    /// increasing byte order.
    pub(super) fn names(self) -> impl Iterator<Item = &'static str> {
        FEATURES
            .iter()
            .enumerate()
            .filter(move |(bit, _)| self.0 & (1_u128 << bit) != 0)
            .map(|(_, spec)| spec.name)
    }
    /// A transported declared set resolved against this consumer's own table
    /// and closed here. Crate gates belong to the defining crate.
    pub(in crate::sema) fn imported<'a, E>(
        names: impl IntoIterator<Item = &'a str>,
        mut pay: impl FnMut(Growth) -> Result<(), E>,
        error: impl Fn(&'static str) -> E,
    ) -> Result<Self, E> {
        let mut result = Self::default();
        for name in names {
            result.insert(
                name,
                &mut pay,
                |_| Ok(true),
                |_| error("unknown source target feature"),
            )?;
        }
        Ok(result)
    }
    #[cfg(test)]
    pub(super) const fn uses_upper_word(self) -> bool {
        self.0 >> 64 != 0
    }
    pub(crate) const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
    pub(crate) const fn covers(self, required: Self) -> bool {
        self.0 & required.0 == required.0
    }
    pub(super) fn insert<E>(
        &mut self,
        name: &str,
        mut pay: impl FnMut(Growth) -> Result<(), E>,
        allowed: impl FnMut(Gate) -> Result<bool, E>,
        error: impl Fn(&'static str) -> E,
    ) -> Result<(), E> {
        let feature = explicit(name, &mut pay, allowed, &error)?;
        self.close(feature, pay, error)
    }
    fn close<E>(
        &mut self,
        feature: Feature,
        mut pay: impl FnMut(Growth) -> Result<(), E>,
        error: impl Fn(&'static str) -> E,
    ) -> Result<(), E> {
        let mut pending = 1_u128 << feature.0;
        while pending != 0 {
            let bit = pending.trailing_zeros();
            pending &= !(1_u128 << bit);
            if self.0 & (1_u128 << bit) != 0 {
                continue;
            }
            let spec = FEATURES
                .get(bit as usize)
                .ok_or_else(|| error("invalid target feature identity"))?;
            pay(Growth {
                work: 1 + spec.implies.len(),
                bytes: 0,
            })?;
            *self = self.union(Self(1_u128 << bit));
            for &parent in spec.implies {
                pending |= 1_u128 << parent;
            }
        }
        Ok(())
    }
}
/// One validated `enable` value: its implication-closed requirements and the
/// explicitly named gated features whose crate gates each reusing site checks.
#[derive(Clone, Copy, Default)]
pub(super) struct Closed {
    features: FeatureSet,
    gated: FeatureSet,
    declared: FeatureSet,
}
impl Closed {
    pub(super) fn insert<E>(
        &mut self,
        name: &str,
        mut pay: impl FnMut(Growth) -> Result<(), E>,
        allowed: impl FnMut(Gate) -> Result<bool, E>,
        error: impl Fn(&'static str) -> E,
    ) -> Result<(), E> {
        let feature = explicit(name, &mut pay, allowed, &error)?;
        if FEATURES[feature.0 as usize].gate.is_some() {
            self.gated = self.gated.union(FeatureSet(1_u128 << feature.0));
        }
        self.declared = self.declared.union(FeatureSet(1_u128 << feature.0));
        self.features.close(feature, pay, error)
    }
    pub(super) const fn features(self) -> FeatureSet {
        self.features
    }
    pub(super) const fn declared(self) -> FeatureSet {
        self.declared
    }
    /// A reusing site pays for and obtains its own crate gate results.
    pub(super) fn require<E>(
        self,
        mut pay: impl FnMut(Growth) -> Result<(), E>,
        mut allowed: impl FnMut(Gate) -> Result<bool, E>,
        error: impl Fn(&'static str) -> E,
    ) -> Result<Self, E> {
        let mut pending = self.gated.0;
        while pending != 0 {
            let bit = pending.trailing_zeros();
            pending &= !(1_u128 << bit);
            let gate = FEATURES
                .get(bit as usize)
                .and_then(|spec| spec.gate)
                .ok_or_else(|| error("invalid target feature identity"))?;
            pay(Growth { work: 1, bytes: 0 })?;
            if !allowed(gate)? {
                return Err(error(
                    "target feature requires its actual crate language gate",
                ));
            }
        }
        Ok(self)
    }
}
/// Pay for one explicit name and its own crate gate; implication is separate.
fn explicit<E>(
    name: &str,
    pay: &mut impl FnMut(Growth) -> Result<(), E>,
    mut allowed: impl FnMut(Gate) -> Result<bool, E>,
    error: &impl Fn(&'static str) -> E,
) -> Result<Feature, E> {
    pay(Growth {
        work: name
            .len()
            .saturating_mul(FEATURES.len().ilog2() as usize + 2),
        bytes: 0,
    })?;
    let feature = named(name)
        .ok_or_else(|| error("target feature is invalid or forbidden for this target"))?;
    if let Some(gate) = FEATURES[feature.0 as usize].gate {
        pay(Growth { work: 1, bytes: 0 })?;
        if !allowed(gate)? {
            return Err(error(
                "target feature requires its actual crate language gate",
            ));
        }
    }
    Ok(feature)
}
fn named(name: &str) -> Option<Feature> {
    FEATURES
        .binary_search_by_key(&name, |spec| spec.name)
        .ok()
        .and_then(|index| u8::try_from(index).ok())
        .map(Feature)
}

#[cfg(test)]
pub(super) fn index_is_complete() -> bool {
    FEATURES
        .iter()
        .enumerate()
        .all(|(index, feature)| named(feature.name).is_some_and(|id| usize::from(id.0) == index))
}
