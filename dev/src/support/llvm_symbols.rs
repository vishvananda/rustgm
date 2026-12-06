//! Reserved LLVM names retain typed operation identity instead of C linkage fallback.
use super::{
    hash::HashMap,
    linkage::SymbolNameId,
    retained::{self, Growth},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Population,
    ReverseBits,
    SwapBytes,
    /// The x86 spin-wait hint.
    Pause,
    Avx2Gather(Gather),
    Unsupported,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GatherLane {
    I32,
    I64,
    F32,
    F64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gather {
    pub lane: GatherLane,
    pub lanes: u8,
    pub offset_bits: u8,
    pub offsets: u8,
}

impl Gather {
    fn named(name: &str) -> Option<Self> {
        let (shape, wide) = name
            .strip_suffix(".256")
            .map_or((name, false), |base| (base, true));
        let (offset, data) = shape.split_once('.')?;
        let lane = match data {
            "d" => GatherLane::I32,
            "q" => GatherLane::I64,
            "ps" => GatherLane::F32,
            "pd" => GatherLane::F64,
            _ => return None,
        };
        let wide_lane = matches!(lane, GatherLane::I64 | GatherLane::F64);
        let (offset_bits, offsets, lanes) = match (offset, wide_lane, wide) {
            ("d", false, true) => (32, 8, 8),
            ("d", true, false) => (32, 4, 2),
            ("d", _, _) => (32, 4, 4),
            ("q", _, false) => (64, 2, if wide_lane { 2 } else { 4 }),
            ("q", _, true) => (64, 4, 4),
            _ => return None,
        };
        Some(Self {
            lane,
            lanes,
            offset_bits,
            offsets,
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Intrinsic {
    pub operation: Operation,
    pub bits: u16,
}
impl Intrinsic {
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        let name = name.strip_prefix("llvm.")?;
        if name == "x86.sse2.pause" {
            return Some(Self {
                operation: Operation::Pause,
                bits: 0,
            });
        }
        if let Some(gather) = name
            .strip_prefix("x86.avx2.gather.")
            .and_then(Gather::named)
        {
            return Some(Self {
                operation: Operation::Avx2Gather(gather),
                bits: 0,
            });
        }
        let parsed = name.rsplit_once(".i").and_then(|(name, width)| {
            let bits = match width {
                "8" => 8,
                "16" => 16,
                "32" => 32,
                "64" => 64,
                "128" => 128,
                _ => return None,
            };
            let operation = match name {
                "ctpop" => Operation::Population,
                "bitreverse" => Operation::ReverseBits,
                "bswap" if bits != 8 => Operation::SwapBytes,
                _ => return None,
            };
            Some(Self { operation, bits })
        });
        Some(parsed.unwrap_or(Self {
            operation: Operation::Unsupported,
            bits: 0,
        }))
    }
}
#[derive(Default)]
pub(crate) struct Catalog {
    entries: HashMap<SymbolNameId, Intrinsic>,
}
impl Catalog {
    pub(crate) fn record(
        &mut self,
        id: SymbolNameId,
        intrinsic: Intrinsic,
        pay: &mut impl FnMut(Growth) -> Result<(), &'static str>,
    ) -> Result<(), &'static str> {
        if self.entries.contains_key(&id) {
            return Ok(());
        }
        if self.entries.len() >= 100_000 {
            return Err("LLVM symbol catalog exceeds profile budget");
        }
        pay(retained::Growth::map::<SymbolNameId, Intrinsic>(
            self.entries.len(),
            self.entries.capacity(),
            1,
        ))?;
        self.entries
            .try_reserve(1)
            .map_err(|_| "LLVM symbol allocation failed")?;
        self.entries.insert(id, intrinsic);
        Ok(())
    }
    pub(crate) fn get(&self, id: SymbolNameId) -> Option<Intrinsic> {
        self.entries.get(&id).copied()
    }
}
