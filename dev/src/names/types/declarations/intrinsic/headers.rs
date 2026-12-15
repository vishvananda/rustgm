//! Pinned, declaration-only profiles for standalone intrinsic inspection.
//! The signature facts are independent of the compiler's execution bindings.
mod prototype_tables;
use super::{Checker, DefId, Graph, Role, Site, TypeId, generics, store};
use crate::syntax::items::GenericKind;
use prototype_tables::{NAMES, PROFILES};
use store::{Region as Lifetime, Shape, Types};
pub(super) fn profile(name: &str) -> Option<&'static Profile> {
    let index = NAMES.binary_search_by_key(&name, |(key, _)| *key).ok()?;
    PROFILES.get(usize::from(NAMES.get(index)?.1))
}
#[derive(Clone, Copy)]
pub(super) enum Region {
    Static,
    Bound(u8),
}
#[derive(Clone, Copy)]
pub(super) enum Scalar {
    Bool,
    F16,
    F32,
    F64,
    F128,
    I32,
    Isize,
    Str,
    U8,
    U32,
    Usize,
}
impl Scalar {
    pub(super) const fn name(self) -> &'static str {
        match self {
            Self::Bool => "bool",
            Self::F16 => "f16",
            Self::F32 => "f32",
            Self::F64 => "f64",
            Self::F128 => "f128",
            Self::I32 => "i32",
            Self::Isize => "isize",
            Self::Str => "str",
            Self::U8 => "u8",
            Self::U32 => "u32",
            Self::Usize => "usize",
        }
    }
}
#[derive(Clone, Copy)]
pub(super) enum Term {
    Unit,
    Never,
    Scalar(Scalar),
    Parameter(u8),
    Region(u8),
    Pointer(bool, &'static Self),
    Reference(bool, Region, &'static Self),
    Tuple(&'static [Self]),
    Language(Role, &'static [Self]),
    Array(&'static Self, u64),
    Function(bool, &'static [Self], &'static Self),
    OwnedBox,
}
pub(super) struct Profile {
    pub types: u8,
    pub consts: u8,
    pub unsafe_: bool,
    pub inputs: &'static [Term],
    pub output: Term,
    pub work: u8,
}

impl Checker<'_> {
    pub(in crate::names::types::declarations) fn validate_intrinsic_header(
        &self,
        id: DefId,
        site: Site,
        signature: TypeId,
    ) -> super::Result<()> {
        let mismatch = || self.error(site, "incorrect source intrinsic header");
        let expected =
            profile(self.graph.names.get(self.graph.def(id).name)).ok_or_else(mismatch)?;
        let types = &self.typed.types;
        let Shape::Function {
            binders,
            parameters,
            result,
            unsafe_,
            abi: store::Abi::Rust,
            variadic: false,
        } = types.get(signature)
        else {
            return Err(mismatch());
        };
        let formals = &self.generics.parameters[self.generics.range(id)];
        let type_count = usize::from(expected.types);
        if unsafe_ != expected.unsafe_ || formals.len() != type_count + usize::from(expected.consts)
        {
            return Err(mismatch());
        }
        let mut arguments = Vec::with_capacity(type_count);
        for (slot, formal) in formals.iter().enumerate() {
            if slot < type_count && matches!(formal.kind, GenericKind::Type) {
                arguments.push(self.typed.definitions[formal.def.index()].ok_or_else(mismatch)?);
            } else if slot < type_count || !matches!(formal.kind, GenericKind::Const) {
                return Err(mismatch());
            }
        }
        let mut header = Header {
            types,
            graph: self.graph,
            arguments: &arguments,
            regions: [None; 3],
            binders,
            remaining: expected.work,
        };
        if header.list(expected.inputs, types.lists.get(parameters))
            && header.accepts(expected.output, result)
        {
            Ok(())
        } else {
            Err(mismatch())
        }
    }
}

/// Only recurse into the fixed terms from the profile. A nominal type is
/// matched by its language item and arguments, never by following its fields.
struct Header<'a> {
    types: &'a Types,
    graph: &'a Graph,
    arguments: &'a [TypeId],
    regions: [Option<Lifetime>; 3],
    binders: u32,
    remaining: u8,
}

impl Header<'_> {
    fn list(&mut self, expected: &[Term], actual: &[TypeId]) -> bool {
        expected.len() == actual.len()
            && expected
                .iter()
                .zip(actual)
                .all(|(&term, &ty)| self.accepts(term, ty))
    }
    fn accepts(&mut self, expected: Term, ty: TypeId) -> bool {
        let Some(left) = self.remaining.checked_sub(1) else {
            return false;
        };
        self.remaining = left;
        let types = self.types;
        match (expected, types.get(ty)) {
            (Term::Unit, _) => ty == store::UNIT,
            (Term::Never, Shape::Never) => true,
            (Term::Scalar(s), Shape::Primitive(p)) => s.name() == p.name(),
            (Term::Parameter(i), _) => self.arguments.get(usize::from(i)) == Some(&ty),
            (Term::Pointer(m, t), Shape::Pointer(flag, inner)) => {
                m == flag && self.accepts(*t, inner)
            }
            (Term::Reference(m, r, t), Shape::Reference(flag, life, inner)) => {
                m == flag && self.region(r, life) && self.accepts(*t, inner)
            }
            (Term::Tuple(members), Shape::Tuple(list)) => self.list(members, types.lists.get(list)),
            (Term::Array(element, n), Shape::Array(inner, len)) => {
                n == store::array_length(len) && self.accepts(*element, inner)
            }
            (
                Term::Function(safety, inputs, output),
                Shape::Function {
                    binders: 0,
                    parameters,
                    result,
                    unsafe_,
                    abi: store::Abi::Rust,
                    variadic: false,
                },
            ) => {
                safety == unsafe_
                    && self.list(inputs, types.lists.get(parameters))
                    && self.accepts(*output, result)
            }
            (Term::OwnedBox, _) => self.accepts(
                Term::Language(
                    Role::OwnedBox,
                    &[Term::Language(Role::MaybeUninit, &[Term::Parameter(0)])],
                ),
                ty,
            ),
            (Term::Language(role, args), Shape::Aggregate(owner, _, regions, arguments)) => {
                if self.graph.role(role) != Some(owner) {
                    return false;
                }
                let mut lifetimes = types.region_lists.get(regions).iter();
                let mut values = types.arguments.get(arguments).iter();
                for &arg in args {
                    let matches = if let Term::Region(slot) = arg {
                        lifetimes
                            .next()
                            .is_some_and(|&life| self.region(Region::Bound(slot), life))
                    } else if let Some(generics::Argument::Type(value)) = values.next() {
                        value
                            .concrete()
                            .is_some_and(|inner| self.accepts(arg, inner))
                    } else {
                        false
                    };
                    if !matches {
                        return false;
                    }
                }
                lifetimes.next().is_none() && values.next().is_none()
            }
            _ => false,
        }
    }
    fn region(&mut self, expected: Region, actual: Lifetime) -> bool {
        let Region::Bound(index) = expected else {
            return actual == Lifetime::Static;
        };
        let key = usize::from(index);
        if !matches!(actual,Lifetime::Bound{depth:0,index:i} if i<self.binders)
            || self
                .regions
                .iter()
                .enumerate()
                .any(|(i, &slot)| i != key && slot == Some(actual))
        {
            return false;
        }
        self.regions
            .get_mut(key)
            .is_some_and(|entry| *entry.get_or_insert(actual) == actual)
    }
}
