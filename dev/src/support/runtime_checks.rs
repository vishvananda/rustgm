//! Immutable compilation settings and body-owned decisions precede code generation.
/// The compilation profile owns `cfg(panic)`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PanicStrategy {
    #[default]
    Abort,
    Unwind,
}
impl PanicStrategy {
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Abort => "abort",
            Self::Unwind => "unwind",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct RuntimeCheckConfig {
    flags: u8,
}
impl RuntimeCheckConfig {
    const UB_CHECKS: u8 = 1;
    const UNWIND: u8 = 2;

    /// The course profile disables debug assertions and therefore UB checks by default.
    #[must_use]
    pub const fn with_ub_checks(ub_checks: bool) -> Self {
        Self {
            flags: ub_checks as u8,
        }
    }
    #[must_use]
    pub const fn ub_checks(self) -> bool {
        self.flags & Self::UB_CHECKS != 0
    }
    pub(crate) const fn with_panic_strategy(self, strategy: PanicStrategy) -> Self {
        let unwind = match strategy {
            PanicStrategy::Abort => 0,
            PanicStrategy::Unwind => Self::UNWIND,
        };
        Self {
            flags: (self.flags & !Self::UNWIND) | unwind,
        }
    }
    pub(crate) const fn panic_strategy(self) -> PanicStrategy {
        if self.flags & Self::UNWIND == 0 {
            PanicStrategy::Abort
        } else {
            PanicStrategy::Unwind
        }
    }
}

/// A deferred decision is data; executing a call still requires its ordinary proof.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RuntimeCheckBinding {
    Frozen(bool),
    Deferred,
}
impl RuntimeCheckBinding {
    #[must_use]
    pub const fn for_crate(preserve: bool, producer: RuntimeCheckConfig) -> Self {
        if preserve {
            Self::Deferred
        } else {
            Self::Frozen(producer.ub_checks())
        }
    }
    #[must_use]
    pub const fn resolve(self, generation: RuntimeCheckConfig) -> bool {
        match self {
            Self::Frozen(value) => value,
            Self::Deferred => generation.ub_checks(),
        }
    }
}
