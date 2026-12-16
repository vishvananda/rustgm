use super::SourceIntrinsic;
use crate::names::external::AtomicOp;

#[derive(Clone, Copy)]
pub(in crate::names) enum SourceAtomic {
    Memory(AtomicOp),
    Extremum { operation: AtomicOp, signed: bool },
    Fence { signal: bool },
}

impl SourceAtomic {
    pub(in crate::names) fn type_parameters(self) -> usize {
        use AtomicOp::{FetchAdd, FetchAnd, FetchNand, FetchOr, FetchSub, FetchXor};
        match self {
            Self::Fence { .. } => 0,
            Self::Memory(FetchAdd | FetchSub | FetchAnd | FetchNand | FetchOr | FetchXor) => 2,
            _ => 1,
        }
    }

    pub(in crate::names) fn order_parameters(self) -> usize {
        match self {
            Self::Memory(operation) if operation.exchange() => 2,
            _ => 1,
        }
    }
}

impl SourceIntrinsic {
    pub(in crate::names) fn atomic(self) -> Option<SourceAtomic> {
        use AtomicOp::{
            CompareExchange, CompareExchangeWeak, FetchAdd, FetchAnd, FetchMax, FetchMin,
            FetchNand, FetchOr, FetchSub, FetchXor, Load, Store, Swap,
        };
        use SourceAtomic::{Extremum, Fence, Memory};
        Some(match self {
            Self::AtomicCompareExchange => Memory(CompareExchange),
            Self::AtomicCompareExchangeWeak => Memory(CompareExchangeWeak),
            Self::AtomicLoad => Memory(Load),
            Self::AtomicStore => Memory(Store),
            Self::AtomicSwap => Memory(Swap),
            Self::AtomicAdd => Memory(FetchAdd),
            Self::AtomicSub => Memory(FetchSub),
            Self::AtomicAnd => Memory(FetchAnd),
            Self::AtomicNand => Memory(FetchNand),
            Self::AtomicOr => Memory(FetchOr),
            Self::AtomicXor => Memory(FetchXor),
            Self::AtomicMax => Extremum {
                operation: FetchMax,
                signed: true,
            },
            Self::AtomicMin => Extremum {
                operation: FetchMin,
                signed: true,
            },
            Self::AtomicUnsignedMin => Extremum {
                operation: FetchMin,
                signed: false,
            },
            Self::AtomicUnsignedMax => Extremum {
                operation: FetchMax,
                signed: false,
            },
            Self::AtomicFence => Fence { signal: false },
            Self::AtomicSignalFence => Fence { signal: true },
            _ => return None,
        })
    }
}
