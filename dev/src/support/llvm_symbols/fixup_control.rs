use super::VectorWidth;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FloatFixup {
    pub width: VectorWidth,
    pub double: bool,
    pub scalar: bool,
    pub zero: bool,
}

impl FloatFixup {
    pub(super) fn named(stem: &str) -> Option<Self> {
        let stem = stem.strip_prefix("avx512.")?;
        let (zero, form) = if let Some(form) = stem.strip_prefix("maskz.fixupimm.") {
            (true, form)
        } else {
            (false, stem.strip_prefix("mask.fixupimm.")?)
        };
        let (double, scalar, width) = match form.split_once('.') {
            None if form == "ss" => (false, true, VectorWidth::Xmm),
            None if form == "sd" => (true, true, VectorWidth::Xmm),
            Some((lane, size)) if matches!(lane, "ps" | "pd") => {
                let width = match size {
                    "128" => VectorWidth::Xmm,
                    "256" => VectorWidth::Ymm,
                    "512" => VectorWidth::Zmm,
                    _ => return None,
                };
                (lane == "pd", false, width)
            }
            _ => return None,
        };
        Some(Self {
            width,
            double,
            scalar,
            zero,
        })
    }
}
