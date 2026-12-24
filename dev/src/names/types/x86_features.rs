use super::{Checker, DefId, FileId, Graph, HashMap, Offset, Result, Site, TypedCrate, metadata};
use crate::syntax::configuration::NameAttribute;
use crate::syntax::items::ItemKind;
use crate::token_tree::{Delimiter, TreeId, TreeKind};

// The Linux x86-64 target vocabulary and implication edges follow the pinned
// Rust x86 target table. The order is used by the function metadata wire format.
macro_rules! x86_features {
    ($($id:ident $name:literal $gate:expr => [$($implied:ident),*]),+ $(,)?) => {
        #[allow(dead_code)]
        #[repr(u8)]
        enum Feature { $($id),+ }

        const FEATURES: &[(&str, Option<&str>, u128)] = &[
            $(($name, $gate, 0 $(| (1 << Feature::$implied as u8))*)),+
        ];
    };
}

pub(crate) fn supported_feature_names() -> impl Iterator<Item = &'static str> {
    FEATURES.iter().map(|&(name, _, _)| name)
}

x86_features! {
    Adx "adx" None => [],
    Aes "aes" None => [Sse2],
    AmxAvx512 "amx-avx512" Some("x86_amx_intrinsics") => [AmxTile],
    AmxBf16 "amx-bf16" Some("x86_amx_intrinsics") => [AmxTile],
    AmxComplex "amx-complex" Some("x86_amx_intrinsics") => [AmxTile],
    AmxFp16 "amx-fp16" Some("x86_amx_intrinsics") => [AmxTile],
    AmxFp8 "amx-fp8" Some("x86_amx_intrinsics") => [AmxTile],
    AmxInt8 "amx-int8" Some("x86_amx_intrinsics") => [AmxTile],
    AmxMovrs "amx-movrs" Some("x86_amx_intrinsics") => [AmxTile],
    AmxTf32 "amx-tf32" Some("x86_amx_intrinsics") => [AmxTile],
    AmxTile "amx-tile" Some("x86_amx_intrinsics") => [],
    Apxf "apxf" Some("apx_target_feature") => [],
    Avx "avx" None => [Sse42],
    Avx101 "avx10.1" Some("avx10_target_feature") => [Avx512bf16, Avx512bitalg, Avx512bw, Avx512cd, Avx512dq, Avx512f, Avx512fp16, Avx512ifma, Avx512vbmi, Avx512vbmi2, Avx512vl, Avx512vnni, Avx512vpopcntdq],
    Avx102 "avx10.2" Some("avx10_target_feature") => [Avx101, Avxvnni, Avxvnniint8, Avxvnniint16],
    Avx2 "avx2" None => [Avx],
    Avx512bf16 "avx512bf16" None => [Avx512bw],
    Avx512bitalg "avx512bitalg" None => [Avx512bw],
    Avx512bw "avx512bw" None => [Avx512f],
    Avx512cd "avx512cd" None => [Avx512f],
    Avx512dq "avx512dq" None => [Avx512f],
    Avx512f "avx512f" None => [Avx2, Fma, F16c],
    Avx512fp16 "avx512fp16" None => [Avx512bw],
    Avx512ifma "avx512ifma" None => [Avx512f],
    Avx512vbmi "avx512vbmi" None => [Avx512bw],
    Avx512vbmi2 "avx512vbmi2" None => [Avx512bw],
    Avx512vl "avx512vl" None => [Avx512f],
    Avx512vnni "avx512vnni" None => [Avx512f],
    Avx512vp2intersect "avx512vp2intersect" None => [Avx512f],
    Avx512vpopcntdq "avx512vpopcntdq" None => [Avx512f],
    Avxifma "avxifma" None => [Avx2],
    Avxneconvert "avxneconvert" None => [Avx2],
    Avxvnni "avxvnni" None => [Avx2],
    Avxvnniint16 "avxvnniint16" None => [Avx2],
    Avxvnniint8 "avxvnniint8" None => [Avx2],
    Bmi1 "bmi1" None => [],
    Bmi2 "bmi2" None => [],
    Clflushopt "clflushopt" Some("clflushopt_target_feature") => [],
    Cmpxchg16b "cmpxchg16b" None => [],
    Ermsb "ermsb" Some("ermsb_target_feature") => [],
    F16c "f16c" None => [Avx],
    Fma "fma" None => [Avx],
    Fma4 "fma4" Some("fma4_target_feature") => [Avx, Sse4a],
    Fxsr "fxsr" None => [],
    Gfni "gfni" None => [Sse2],
    Kl "kl" None => [Sse2],
    Lahfsahf "lahfsahf" Some("lahfsahf_target_feature") => [],
    Lzcnt "lzcnt" None => [],
    Movbe "movbe" None => [],
    Movrs "movrs" Some("movrs_target_feature") => [],
    Pclmulqdq "pclmulqdq" None => [Sse2],
    Popcnt "popcnt" None => [],
    Prfchw "prfchw" Some("prfchw_target_feature") => [],
    Rdrand "rdrand" None => [],
    Rdseed "rdseed" None => [],
    Rtm "rtm" Some("rtm_target_feature") => [],
    Sha "sha" None => [Sse2],
    Sha512 "sha512" None => [Avx2],
    Sm3 "sm3" None => [Avx],
    Sm4 "sm4" None => [Avx2],
    Sse "sse" None => [],
    Sse2 "sse2" None => [Sse],
    Sse3 "sse3" None => [Sse2],
    Sse41 "sse4.1" None => [Ssse3],
    Sse42 "sse4.2" None => [Sse41],
    Sse4a "sse4a" None => [Sse3],
    Ssse3 "ssse3" None => [Sse3],
    Tbm "tbm" None => [],
    Vaes "vaes" None => [Avx2, Aes],
    Vpclmulqdq "vpclmulqdq" None => [Avx, Pclmulqdq],
    Widekl "widekl" None => [Kl],
    X87 "x87" Some("x87_target_feature") => [],
    Xop "xop" Some("xop_target_feature") => [Fma4, Avx, Sse4a],
    Xsave "xsave" None => [],
    Xsavec "xsavec" None => [Xsave],
    Xsaveopt "xsaveopt" None => [Xsave],
    Xsaves "xsaves" None => [Xsave],
}

const IMPLIED_FEATURES: [u128; FEATURES.len()] = {
    let mut implied = [0; FEATURES.len()];
    let mut i = 0;
    while i < implied.len() {
        let mut pending = 1u128 << i;
        while pending != 0 {
            let feature = pending.trailing_zeros() as usize;
            let bit = 1 << feature;
            implied[i] |= bit;
            pending = (pending ^ bit) | (FEATURES[feature].2 & !implied[i]);
        }
        i += 1;
    }
    implied
};

#[derive(Clone, Copy, Default)]
pub(super) struct TargetFeatures([u64; 2]);

#[cfg(test)]
const _: () = assert!(std::mem::size_of::<(DefId, TargetFeatures)>() == 24);
// A declaration can require target features at a safe call site without
// authorizing unsafe operations in its own body. Keep this with the feature
// bits in the sparse function row and in its existing metadata word.
const IMPLICIT_SAFETY: u128 = 1 << 127;
const _: () = assert!(FEATURES.len() < 127);

impl TargetFeatures {
    pub(super) fn is_empty(self) -> bool {
        self.0 == [0; 2]
    }

    pub(super) fn bits(self) -> u128 {
        u128::from(self.0[0]) | (u128::from(self.0[1]) << 64)
    }

    pub(super) fn from_bits(bits: u128) -> Option<Self> {
        let features = bits & !IMPLICIT_SAFETY;
        if features == 0 || features >> FEATURES.len() != 0 {
            return None;
        }
        let mut pending = features;
        while pending != 0 {
            let index = pending.trailing_zeros() as usize;
            if IMPLIED_FEATURES[index] & !bits != 0 {
                return None;
            }
            pending &= pending - 1;
        }
        Some(Self::mask(bits))
    }

    pub(super) fn includes(self, required: Self) -> bool {
        let required = required.bits() & !IMPLICIT_SAFETY;
        self.bits() & required == required
    }

    pub(super) fn implicit_safety(self) -> bool {
        self.bits() & IMPLICIT_SAFETY != 0
    }

    pub(super) fn inherited(self) -> Self {
        Self::mask(self.bits() & !IMPLICIT_SAFETY)
    }

    pub(super) fn enables(self, name: &str) -> bool {
        index(name).is_some_and(|index| self.bits() & (1 << index) != 0)
    }

    fn mask(bits: u128) -> Self {
        Self([crate::numeric::low_word(bits), (bits >> 64) as u64])
    }

    fn add_mask(&mut self, closed_features: u128) {
        *self = Self::mask(self.bits() | closed_features);
    }
}

fn index(name: &str) -> Option<usize> {
    FEATURES
        .binary_search_by_key(&name, |&(spelling, _, _)| spelling)
        .ok()
}

impl TypedCrate {
    pub(super) fn target_features(&self, def: DefId) -> TargetFeatures {
        self.target_features
            .as_ref()
            .and_then(|features| features.get(&def))
            .copied()
            .unwrap_or_default()
    }

    pub(super) fn set_target_features(&mut self, def: DefId, features: TargetFeatures) {
        self.target_features
            .get_or_insert_with(Box::default)
            .insert(def, features);
    }
}

impl Checker<'_> {
    pub(super) fn read_target_features(
        &mut self,
        def: DefId,
        input: &mut metadata::DeclarationReader<'_, '_>,
    ) -> crate::names::metadata::WireResult<()> {
        let bits = input.row.bits()?;
        let features = TargetFeatures::from_bits(bits)
            .ok_or("invalid metadata target feature requirements")?;
        self.typed.set_target_features(def, features);
        Ok(())
    }

    pub(super) fn collect_target_features(&mut self) -> Result<()> {
        let mut declarations = HashMap::<Site, (TargetFeatures, Offset)>::default();
        for (index, file) in self.graph.modules.files.iter().enumerate() {
            for &(node, attribute) in &file.configuration.name_attributes {
                let NameAttribute::TargetFeature(offset, group) = attribute else {
                    continue;
                };
                let Some(node) = file.unwrap(node) else {
                    continue;
                };
                let file_id = FileId::new(index);
                let source = Site {
                    file: file_id,
                    node,
                };
                let Some(ItemKind::Function {
                    body: Some(_),
                    qualifiers,
                    ..
                }) = self.graph.item_kind_at(source)
                else {
                    return Err(self.graph.project_type_diagnostic(
                        file_id,
                        offset,
                        "target_feature requires a function",
                    ));
                };
                let features = read(self.graph, source, offset, group)?;
                let (enabled, _) = declarations
                    .entry(source)
                    .or_insert((TargetFeatures::default(), offset));
                enabled.add_mask(features.bits());
                if !qualifiers.is_unsafe() {
                    enabled.add_mask(IMPLICIT_SAFETY);
                }
            }
        }
        if !declarations.is_empty() {
            let main = self.graph.main_binding();
            for (index, definition) in self.graph.definitions.locals() {
                let Some((source, features, offset)) = definition.site.and_then(|source| {
                    declarations
                        .get(&source)
                        .map(|&(features, offset)| (source, features, offset))
                }) else {
                    continue;
                };
                let def = DefId::new(index);
                if !self.graph.modules.no_main && main == Some(def) {
                    return Err(self.error(source, "target_feature is forbidden on main"));
                }
                if features.implicit_safety()
                    && self
                        .graph
                        .scope(definition.scope)
                        .flags
                        .has(crate::names::ScopeFlags::TRAIT_BODY)
                {
                    return Err(self.graph.project_type_diagnostic(
                        source.file,
                        offset,
                        "target_feature cannot be applied to a safe trait method",
                    ));
                }
                if self.library.and_then(|library| library.panic_handler) == Some(def)
                    || self
                        .graph
                        .role(crate::names::source_bindings::Role::PanicImpl)
                        == Some(def)
                {
                    return Err(
                        self.error(source, "target_feature is forbidden on a panic handler")
                    );
                }
                if let Some(at) = self
                    .attributes
                    .as_ref()
                    .and_then(|attrs| attrs.always_inline(source))
                {
                    return Err(self.graph.project_type_diagnostic(
                        source.file,
                        at,
                        "cannot use `#[inline(always)]` with `#[target_feature]`",
                    ));
                }
                if self
                    .attributes
                    .as_ref()
                    .and_then(|attrs| attrs.naked.as_ref())
                    .is_some_and(|naked| naked.contains(&source))
                {
                    return Err(
                        self.error(source, "target_feature is forbidden on a naked function")
                    );
                }
                if self.listing.types && self.graph.is_const_function(source) {
                    self.constants.calls = true;
                }
                self.typed.set_target_features(def, features);
            }
        }
        Ok(())
    }
}

fn read(
    graph: &Graph,
    source: Site,
    offset: Offset,
    group: Option<TreeId>,
) -> Result<TargetFeatures> {
    let file = graph.modules.file(source.file);
    let forest = &file.arena.forest;
    let malformed = || {
        graph.project_type_diagnostic(
            source.file,
            offset,
            "expected target_feature(enable = \"feature\")",
        )
    };
    let id = group
        .filter(|&id| {
            matches!(
                forest.nodes[id as usize].kind,
                TreeKind::Group(Delimiter::Paren)
            )
        })
        .ok_or_else(malformed)?;
    let mut arguments = forest.group_contents(id).peekable();
    let mut features = TargetFeatures::default();
    loop {
        let word = arguments.next().ok_or_else(malformed)?;
        let equals = arguments.next().ok_or_else(malformed)?;
        if file.source.spelling(word.1.span) != "enable"
            || file.source.spelling(equals.1.span) != "="
        {
            return Err(malformed());
        }
        let (value, _) = arguments.next().ok_or_else(malformed)?;
        let names = crate::names::source_bindings::string_value(file, value).ok_or_else(|| {
            graph.project_type_diagnostic(
                source.file,
                offset,
                "target_feature requires a string literal",
            )
        })?;
        for name in names.split(',').map(str::trim) {
            let feature = index(name).ok_or_else(|| {
                graph.project_type_diagnostic(
                    source.file,
                    word.1.span.start,
                    "target feature is invalid or forbidden for this target",
                )
            })?;
            if let Some(gate) = FEATURES[feature].1
                && !graph.requests_feature(gate)
            {
                return Err(graph.project_type_diagnostic(
                    source.file,
                    word.1.span.start,
                    "target feature requires its actual crate language gate",
                ));
            }
            features.add_mask(IMPLIED_FEATURES[feature]);
        }
        match arguments.next() {
            Some((_, token)) if file.source.spelling(token.span) == "," => {
                if arguments.peek().is_none() {
                    return Ok(features);
                }
            }
            None => return Ok(features),
            _ => return Err(malformed()),
        }
    }
}
