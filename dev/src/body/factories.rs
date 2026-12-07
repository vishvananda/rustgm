//! Only the corresponding checked factory validator can construct each permit.
use crate::types::instance::Instance;
pub(crate) enum Permit {
    Primitive(super::primitive_methods::Permit),
    FunctionPointer(super::pointers::Permit),
    Clone(super::clone_shims::Permit),
    Future(Box<super::coroutines::Permit>),
    Generator(super::generators::Permit),
    Lending(super::lending::Permit),
}
impl Permit {
    pub(crate) const fn instance(&self) -> Option<Instance> {
        match self {
            Self::Primitive(permit) => Some(permit.instance()),
            Self::FunctionPointer(permit) => Some(permit.instance()),
            Self::Clone(permit) => Some(permit.instance()),
            Self::Future(permit) => permit.instance(),
            Self::Generator(permit) => Some(permit.instance()),
            Self::Lending(permit) => Some(permit.instance()),
        }
    }
    pub(crate) fn future(&self) -> Option<&super::coroutines::Permit> {
        match self {
            Self::Future(permit) => Some(permit),
            _ => None,
        }
    }
    pub(crate) const fn generator(&self) -> Option<&super::generators::Permit> {
        match self {
            Self::Generator(permit) => Some(permit),
            _ => None,
        }
    }
}

#[cfg(test)]
const _: [(); 16] = [(); size_of::<Permit>()];
