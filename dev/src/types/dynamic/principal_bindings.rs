//! An object's type keeps its principal's elaborated supertrait bindings.
use super::{ItemId, Store, guarantees::Promise};
use crate::support::hash::{HashMap, HashSet};
use crate::types::{GenericArgs, Kind, RegionId, TypeId, arguments::Argument, outlives::Pair};

/// The most type nodes one principal's binding results visit.
const MAX_VISITS: usize = 1 << 20;

/// One outlives requirement of a binding result, in the principal's argument
/// slots: a lifetime or type argument outlives a lifetime argument.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct Requirement {
    longer: Longer,
    shorter: Promise,
}
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Longer {
    Region(Promise),
    Type(usize),
}

/// One object's binding requirement, with its inputs at the object's binder.
pub(crate) enum BindingBound {
    Regions(Pair),
    Type(TypeId, RegionId),
}

struct Walk {
    regions: HashMap<RegionId, usize>,
    types: HashMap<TypeId, usize>,
    visits: usize,
    seen: HashSet<Requirement>,
    requirements: Vec<Requirement>,
}
impl Walk {
    fn region(&self, region: RegionId) -> Option<Promise> {
        if region == RegionId::STATIC {
            return Some(Promise::Static);
        }
        self.regions.get(&region).copied().map(Promise::Argument)
    }
    fn visit(&mut self) -> Result<(), &'static str> {
        self.visits = self.visits.saturating_add(1);
        if self.visits > MAX_VISITS {
            return Err("object binding requirements exceed their work limit");
        }
        Ok(())
    }
    fn require(&mut self, longer: Longer, shorter: Promise) {
        let requirement = Requirement { longer, shorter };
        if longer != Longer::Region(Promise::Static)
            && longer != Longer::Region(shorter)
            && self.seen.insert(requirement)
        {
            self.requirements.push(requirement);
        }
    }
    /// A well-formed result requires each reference's referent to outlive its
    /// lifetime. Types outside the template's slots add nothing.
    fn formed(&mut self, types: &Store, root: TypeId) -> Result<(), &'static str> {
        let mut work = vec![root];
        while let Some(ty) = work.pop() {
            self.visit()?;
            match types.kind(ty).ok_or("invalid object binding result")? {
                Kind::Reference {
                    region, referent, ..
                } => {
                    if let Some(shorter) = self.region(region) {
                        self.components(types, referent, shorter)?;
                    }
                    work.push(referent);
                }
                kind => children(types, kind, &mut work)?,
            }
        }
        Ok(())
    }
    /// Require every lifetime and type argument that `root` outlives `shorter`
    /// through.
    fn components(
        &mut self,
        types: &Store,
        root: TypeId,
        shorter: Promise,
    ) -> Result<(), &'static str> {
        let mut work = vec![root];
        while let Some(ty) = work.pop() {
            self.visit()?;
            match types.kind(ty).ok_or("invalid object binding component")? {
                Kind::Parameter(_) => {
                    if let Some(&index) = self.types.get(&ty) {
                        self.require(Longer::Type(index), shorter);
                    }
                }
                Kind::Reference {
                    region, referent, ..
                } => {
                    if let Some(longer) = self.region(region) {
                        self.require(Longer::Region(longer), shorter);
                    }
                    work.push(referent);
                }
                Kind::Adt(_, arguments) => {
                    self.adt_components(types, arguments, shorter, &mut work)?;
                }
                Kind::Pointer { pointee, .. } => work.push(pointee),
                kind => children(types, kind, &mut work)?,
            }
        }
        Ok(())
    }
    /// An ADT's lifetime arguments outlive `shorter` directly; its type
    /// arguments are components to visit.
    fn adt_components(
        &mut self,
        types: &Store,
        arguments: GenericArgs,
        shorter: Promise,
        work: &mut Vec<TypeId>,
    ) -> Result<(), &'static str> {
        for argument in types
            .arguments(arguments)
            .ok_or("invalid object binding arguments")?
        {
            match argument {
                Argument::Lifetime(region) => {
                    if let Some(longer) = self.region(region) {
                        self.require(Longer::Region(longer), shorter);
                    }
                }
                Argument::Type(ty) => work.push(ty),
                Argument::Const(_) => {}
            }
        }
        Ok(())
    }
}

/// The type arguments and elements a result's well-formedness reaches.
fn children(types: &Store, kind: Kind, work: &mut Vec<TypeId>) -> Result<(), &'static str> {
    match kind {
        Kind::Adt(_, arguments) => work.extend(
            types
                .arguments(arguments)
                .ok_or("invalid object binding arguments")?
                .filter_map(|argument| match argument {
                    Argument::Type(ty) => Some(ty),
                    _ => None,
                }),
        ),
        Kind::Tuple(list) => work.extend(
            types
                .list(list)
                .ok_or("invalid object binding tuple")?
                .iter()
                .copied(),
        ),
        Kind::Array { element, .. } | Kind::ArrayTerm { element, .. } | Kind::Slice(element) => {
            work.push(element);
        }
        _ => {}
    }
    Ok(())
}

impl Store {
    /// Record what the results of a principal's elaborated supertrait bindings
    /// require, written in the template's `arguments`. rustc 1.98.0 keeps those
    /// bindings in the object type, so `dyn Tr<'a, T>` with
    /// `trait Tr<'a, T>: It<Item = &'a T>` requires and implies `T: 'a`.
    pub(crate) fn declare_dynamic_bindings(
        &mut self,
        item: ItemId,
        arguments: GenericArgs,
        results: &[TypeId],
    ) -> Result<(), &'static str> {
        let mut walk = Walk {
            regions: HashMap::default(),
            types: HashMap::default(),
            visits: 0,
            seen: HashSet::default(),
            requirements: Vec::new(),
        };
        let template = self
            .arguments(arguments)
            .ok_or("invalid object binding template")?;
        for (index, argument) in template.enumerate() {
            match argument {
                Argument::Lifetime(region) => {
                    walk.regions.insert(region, index);
                }
                Argument::Type(ty) => {
                    walk.types.insert(ty, index);
                }
                Argument::Const(_) => {}
            }
        }
        for &result in results {
            walk.formed(self, result)?;
        }
        let requirements = walk.requirements.into_boxed_slice();
        let storage = self.dynamics.get_or_insert_with(Default::default);
        match storage.binding_bounds.entry(item) {
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(requirements);
            }
            std::collections::hash_map::Entry::Occupied(entry) if *entry.get() == requirements => {}
            std::collections::hash_map::Entry::Occupied(_) => {
                return Err("conflicting object binding requirements");
            }
        }
        Ok(())
    }

    /// The binding requirements of the object `ty` at `depth`. Its inputs are
    /// at the object's binder, one level below `depth`.
    pub(crate) fn dynamic_binding_bounds(
        &self,
        ty: TypeId,
        depth: u16,
    ) -> Result<impl Iterator<Item = Result<Option<BindingBound>, &'static str>> + '_, &'static str>
    {
        let Some(Kind::Dynamic {
            shape, arguments, ..
        }) = self.kind(ty)
        else {
            return Err("object binding query requires a dynamic type");
        };
        let shape = self
            .dynamic_shape(shape)
            .ok_or("invalid object binding shape")?;
        let requirements = self
            .dynamics
            .as_ref()
            .and_then(|s| shape.principal.and_then(|item| s.binding_bounds.get(&item)))
            .map_or(&[][..], AsRef::as_ref);
        let nested = depth
            .checked_add(1)
            .ok_or("object binding depth overflow")?;
        Ok(requirements.iter().map(move |requirement| {
            let Some(shorter) = self.binding_region(arguments, requirement.shorter, nested)? else {
                return Ok(None);
            };
            Ok(match requirement.longer {
                Longer::Region(longer) => self
                    .binding_region(arguments, longer, nested)?
                    .map(|longer| BindingBound::Regions((longer, shorter))),
                Longer::Type(index) => {
                    let Some(Argument::Type(ty)) =
                        self.arguments(arguments).and_then(|mut a| a.nth(index))
                    else {
                        return Err("object binding input kind mismatch");
                    };
                    Some(BindingBound::Type(ty, shorter))
                }
            })
        }))
    }

    fn binding_region(
        &self,
        arguments: GenericArgs,
        promise: Promise,
        nested: u16,
    ) -> Result<Option<RegionId>, &'static str> {
        match promise {
            Promise::Static => Ok(Some(RegionId::STATIC)),
            Promise::Argument(index) => {
                let Some(Argument::Lifetime(region)) =
                    self.arguments(arguments).and_then(|mut a| a.nth(index))
                else {
                    return Err("object binding lifetime kind mismatch");
                };
                crate::types::outlives::free(region, nested)
            }
        }
    }
}
