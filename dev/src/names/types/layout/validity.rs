use super::super::patterns::ranks;
use super::{
    Graph, HashMap, Layout, LayoutWork, Layouts, Missing, Nominal, Primitive, Result, Shape,
    TypeId, TypedCrate, store,
};
use crate::names::source_bindings::TypeAssertion;
use std::ops::Range;

const ZERO: u8 = 1;
const LEGACY: u8 = 2;
const BOTH: u8 = ZERO | LEGACY;
const FILL: u128 = u128::MAX / u8::MAX as u128;

#[derive(Clone, Copy)]
struct RawValidity {
    scalar: u8,
    storage: u8,
}

impl RawValidity {
    fn uniform(bits: u8) -> Self {
        Self {
            scalar: bits,
            storage: bits,
        }
    }

    fn intersect(self, other: Self) -> Self {
        Self {
            scalar: self.scalar & other.scalar,
            storage: self.storage & other.storage,
        }
    }
}

#[derive(Default)]
pub(super) struct Queries {
    results: HashMap<TypeId, RawValidity>,
    pending: Vec<Work>,
}

enum Work {
    Visit(TypeId),
    Complete(TypeId, Fields),
}

#[derive(Clone)]
enum Fields {
    Tuple(store::List),
    Record(Range<u32>),
    TaggedRecord(Range<u32>, u8),
    Alias(TypeId),
    Niche {
        zero: Range<u32>,
        legacy: Range<u32>,
    },
}

impl Fields {
    fn children<'a>(&self, ty: TypeId, typed: &'a TypedCrate) -> impl Iterator<Item = TypeId> + 'a {
        let (ids, members, alternate, alias) = match self {
            Self::Tuple(elements) => (typed.types.lists.get(*elements), 0..0, 0..0, None),
            Self::Record(fields) | Self::TaggedRecord(fields, _) => {
                (&[][..], fields.clone(), 0..0, None)
            }
            Self::Niche { zero, legacy } => (
                &[][..],
                zero.clone(),
                if zero == legacy { 0..0 } else { legacy.clone() },
                None,
            ),
            Self::Alias(ty) => (&[][..], 0..0, 0..0, Some(*ty)),
        };
        ids.iter()
            .copied()
            .chain(
                members
                    .chain(alternate)
                    .map(move |field| typed.aggregates.field_type(ty, field)),
            )
            .chain(alias)
    }
}

impl LayoutWork {
    pub(in crate::names::types) fn assertion_failure(
        &mut self,
        typed: &TypedCrate,
        graph: &Graph,
        ty: TypeId,
        requirement: TypeAssertion,
    ) -> Result<Option<TypeAssertion>> {
        self.prepare_roots(typed, graph, std::iter::once(ty))?;
        if !self.layouts.get(ty).is_some_and(Layout::inhabited) {
            return Ok(Some(TypeAssertion::Inhabited));
        }
        let bit = match requirement {
            TypeAssertion::Inhabited => return Ok(None),
            TypeAssertion::Zero => ZERO,
            TypeAssertion::Uninitialized => LEGACY,
        };
        let mut queries = self.validity.take().unwrap_or_default();
        let answer = queries.raw(self, typed, graph, ty);
        self.validity = Some(queries);
        Ok((answer?.storage & bit == 0).then_some(requirement))
    }
}

impl Queries {
    fn raw(
        &mut self,
        work: &mut LayoutWork,
        typed: &TypedCrate,
        graph: &Graph,
        root: TypeId,
    ) -> Result<RawValidity> {
        self.pending.clear();
        self.pending.push(Work::Visit(root));
        while let Some(task) = self.pending.pop() {
            let (ty, mut valid) = match task {
                Work::Visit(ty) => {
                    if self.results.contains_key(&ty) {
                        continue;
                    }
                    if let Some(fields) = record_fields(&work.layouts, typed, graph, ty) {
                        self.pending.push(Work::Complete(ty, fields.clone()));
                        self.pending
                            .extend(fields.children(ty, typed).map(Work::Visit));
                        continue;
                    }
                    (ty, leaf(work, typed, graph, ty)?)
                }
                Work::Complete(ty, Fields::Niche { zero, legacy }) => {
                    let valid = |members: Range<u32>| {
                        members
                            .map(|field| {
                                self.results[&typed.aggregates.field_type(ty, field)].scalar
                            })
                            .fold(BOTH, |left, right| left & right)
                    };
                    // The payloads do not impose the pointer dereferenceability
                    // rules of a standalone value on the multi-variant ABI.
                    let bits = if zero == legacy {
                        valid(zero)
                    } else {
                        valid(zero) & ZERO | valid(legacy) & LEGACY
                    };
                    (ty, RawValidity::uniform(bits))
                }
                Work::Complete(ty, fields) => {
                    let joined = fields
                        .children(ty, typed)
                        .map(|child| self.results[&child])
                        .fold(RawValidity::uniform(BOTH), RawValidity::intersect);
                    let valid = match fields {
                        Fields::TaggedRecord(_, tag) => joined.intersect(RawValidity::uniform(tag)),
                        _ => joined,
                    };
                    (ty, valid)
                }
            };
            if let Shape::Aggregate(_, nominal, ..) = typed.types.get(ty)
                && let Some(range) = typed.aggregates.restrictions.get(&nominal)
            {
                let layout = work.layouts.get(ty).ok_or(Missing("computed layout"))?;
                let max = u128::MAX >> (128 - 8 * layout.size.clamp(1, 16));
                let mask = fills(
                    |bits| contains(range.start.unwrap_or(0), range.end.unwrap_or(max), bits),
                    layout.size,
                ) & if range.non_null { LEGACY } else { BOTH };
                valid = valid.intersect(RawValidity::uniform(mask));
            }
            self.results.insert(ty, valid);
        }
        Ok(self.results[&root])
    }
}

fn record_fields(
    layouts: &Layouts,
    crate_data: &TypedCrate,
    graph: &Graph,
    ty: TypeId,
) -> Option<Fields> {
    let layout = layouts.get(ty).filter(|layout| layout.inhabited())?;
    let types = &crate_data.types;
    let aggregates = &crate_data.aggregates;
    match types.get(ty) {
        Shape::Tuple(elements) => Some(Fields::Tuple(elements)),
        Shape::Opaque(..) => types.revealed(ty).map(Fields::Alias),
        Shape::Closure(_, _, _, env) if env != store::UNIT => Some(Fields::Alias(env)),
        Shape::Aggregate(_, index, ..) => {
            let nominal = &aggregates.nominals[index as usize];
            if nominal.is_union {
                return None;
            }
            if let Some(niche) = layouts.nullable.get(&ty) {
                let bytes = niche.carrier.bytes(types);
                let width = u32::try_from(bytes * 8).ok()?;
                let fields = |bits| {
                    let variant = niche.decoded(nominal.variants.clone(), bits, width);
                    aggregates.variants[variant as usize].fields.clone()
                };
                return Some(Fields::Niche {
                    zero: fields(0),
                    legacy: fields(repeated(bytes as u64)),
                });
            }
            let mut inhabited = variants(layouts, crate_data, ty, nominal);
            let selected = inhabited.next()?;
            if inhabited.next().is_none() {
                let fields = aggregates.variants[selected as usize].fields.clone();
                // A direct tag is present even with only one inhabited variant.
                if nominal.is_enum
                    && (nominal.repr.c
                        || nominal.repr.integer.is_some()
                        || graph.compact_layout() && layout.tag.is_some())
                {
                    return Some(Fields::TaggedRecord(
                        fields,
                        enum_tag(layouts, crate_data, graph, ty, index, layout),
                    ));
                }
                return Some(Fields::Record(fields));
            }
            None
        }
        _ => None,
    }
}

fn variants<'a>(
    layouts: &'a Layouts,
    typed: &'a TypedCrate,
    ty: TypeId,
    nominal: &Nominal,
) -> impl Iterator<Item = u32> + 'a {
    nominal.variants.clone().filter(move |&variant| {
        typed.aggregates.variants[variant as usize]
            .fields
            .clone()
            .all(|field| {
                layouts
                    .get(typed.aggregates.field_type(ty, field))
                    .is_some_and(Layout::inhabited)
            })
    })
}

fn leaf(
    work: &mut LayoutWork,
    crate_data: &TypedCrate,
    graph: &Graph,
    ty: TypeId,
) -> Result<RawValidity> {
    let Some(layout) = work.layouts.get(ty).filter(|layout| layout.inhabited()) else {
        return Ok(RawValidity::uniform(0));
    };
    let types = &crate_data.types;
    let result = match types.get(ty) {
        Shape::Primitive(Primitive::Char) => RawValidity::uniform(ZERO),
        Shape::Function { .. } => RawValidity::uniform(LEGACY),
        Shape::Pointer(_, target) | Shape::Reference(_, _, target) => {
            let reference = matches!(types.get(ty), Shape::Reference(..));
            let dynamic = !types.sized(target)
                && crate_data
                    .aggregates
                    .terminal_storage(types, target)
                    .is_some_and(|tail| matches!(types.get(tail), Shape::Object(..)));
            let scalar = if reference || dynamic { LEGACY } else { BOTH };
            let mut storage = if dynamic { 0 } else { scalar };
            if reference && !dynamic {
                work.prepare_roots(crate_data, graph, std::iter::once(target))?;
                if types.foreign_tail(target)
                    || !work
                        .layouts
                        .field_layout(types, target)
                        .is_some_and(|data| data.size == 0 && data.align() == 1)
                {
                    storage = 0;
                }
            }
            RawValidity { scalar, storage }
        }
        Shape::Pattern(base, domain) => {
            let base = types.storage_base(base);
            let bits = match (types.get(base), domain) {
                (Shape::Primitive(kind), Some(domain)) => {
                    let (start, end) = types
                        .type_patterns
                        .as_ref()
                        .ok_or(Missing("type patterns"))?
                        .get(domain)
                        .bounds();
                    fills(
                        |bits| {
                            ranks::rank(kind, bits)
                                .is_some_and(|rank| (start..=end).contains(&rank))
                        },
                        layout.size,
                    )
                }
                (_, None) => LEGACY,
                _ => 0,
            };
            RawValidity::uniform(bits)
        }
        Shape::Aggregate(_, index, ..)
            if crate_data.aggregates.nominals[index as usize].is_enum =>
        {
            RawValidity::uniform(enum_tag(
                &work.layouts,
                crate_data,
                graph,
                ty,
                index,
                layout,
            ))
        }
        // The legacy assertion checks backend validity. Array elements and union
        // fields carry no scalar validity constraint at the outer ABI boundary.
        _ => RawValidity::uniform(BOTH),
    };
    Ok(result)
}

fn enum_tag(
    layouts: &Layouts,
    typed: &TypedCrate,
    graph: &Graph,
    ty: TypeId,
    index: u32,
    layout: Layout,
) -> u8 {
    let aggregates = &typed.aggregates;
    let nominal = &aggregates.nominals[index as usize];
    let Some(tag) = layout.tag else { return BOTH };
    let explicit = nominal.repr.c || nominal.repr.integer.is_some();
    if graph.compact_layout() {
        let bytes = u64::from(tag.width() / 8);
        if nominal.variants_info.fieldless
            && nominal.discriminants.discr_start.is_none()
            && !nominal.discriminants.explicit
        {
            return fills(|bits| bits < nominal.variants.len() as u128, bytes);
        }
        let mask = u128::MAX >> (128 - tag.width());
        return fills(
            |bits| {
                variants(layouts, typed, ty, nominal)
                    .any(|variant| aggregates.discriminant(variant) & mask == bits)
            },
            bytes,
        );
    }
    let signed = tag.is_signed();
    let mut first = u128::MAX;
    let mut last = 0;
    let mut payload_align = 1;
    for variant in variants(layouts, typed, ty, nominal) {
        let raw = aggregates.discriminant(variant);
        let bit = 1 << (tag.width() - 1);
        let rank = if signed {
            (raw & ((bit - 1) | bit)) ^ bit
        } else {
            raw
        };
        first = first.min(rank);
        last = last.max(rank);
        if !explicit {
            for field in aggregates.variants[variant as usize].fields.clone() {
                let field = aggregates.field_type(ty, field);
                if let Some(layout) = layouts.get(field).filter(|layout| layout.size != 0) {
                    payload_align = payload_align.max(layout.align());
                }
            }
        }
    }
    if first > last {
        return 0;
    }
    let bytes = if explicit {
        tag.width() / 8
    } else {
        // Unspecified Rust enum tags can use the narrow discriminant range.
        // Payload layout can enlarge the tag to avoid an alignment gap.
        let sign = 1u128 << (tag.width() - 1);
        let signed = |rank: u128| i128::from_ne_bytes(rank.wrapping_sub(sign).to_ne_bytes());
        let lower = signed(first);
        let upper = signed(last);
        let minimal = if lower >= 0 {
            [1, 2, 4, 8]
                .into_iter()
                .find(|bytes| upper < (1i128 << (8 * bytes)))
                .unwrap_or(8)
        } else {
            [1, 2, 4, 8]
                .into_iter()
                .find(|bytes| {
                    let half = 1i128 << (8 * bytes - 1);
                    lower >= -half && upper < half
                })
                .unwrap_or(8)
        };
        minimal.max(payload_align.min(8))
    };
    fills(
        |bits| {
            let sign = if signed { 1 << (tag.width() - 1) } else { 0 };
            (first..=last).contains(&(bits ^ sign))
        },
        u64::from(bytes),
    )
}

fn repeated(bytes: u64) -> u128 {
    FILL & (u128::MAX >> (128 - 8 * bytes.clamp(1, 16)))
}

fn fills(mut valid: impl FnMut(u128) -> bool, bytes: u64) -> u8 {
    (u8::from(valid(0)) * ZERO) | (u8::from(valid(repeated(bytes))) * LEGACY)
}

fn contains(start: u128, end: u128, value: u128) -> bool {
    if start <= end {
        (start..=end).contains(&value)
    } else {
        value >= start || value <= end
    }
}
