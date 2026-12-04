//! Actual source SIZE initializers and Clone bodies retain ordinary caller proof.
use super::*;
use crate::{
    pipeline::{self, Analysis},
    types::{
        GenericArgs, ItemId, TypeId,
        aggregate::{Definitions, Kind as Aggregate, Repr, Variant},
    },
};
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
const LAYOUT: &str = r#"
pub mod intrinsics {
    #[rustc_intrinsic]pub const fn size_of<T>()->usize;
    #[rustc_intrinsic]pub const fn align_of<T>()->usize;
}
pub trait SizedTypeProperties:Sized {
    #[lang="mem_size_const"]const SIZE:usize=intrinsics::size_of::<Self>();
    #[lang="mem_align_const"]const ALIGN:usize=intrinsics::align_of::<Self>();
}
impl<T>SizedTypeProperties for T{}
pub mod mem {
    pub const fn size_of<T>()->usize{<T as super::SizedTypeProperties>::SIZE}
    pub const fn align_of<T>()->usize{<T as super::SizedTypeProperties>::ALIGN}
}
#[repr(C)]pub struct Pair<T>{tag:u8,value:T}
pub fn generic_size<T>()->usize{mem::size_of::<T>()}
#[unsafe(no_mangle)]pub extern "C" fn scalar_size()->usize{generic_size::<u16>()}
#[unsafe(no_mangle)]pub extern "C" fn array_size()->usize{generic_size::<[u16;3]>()}
#[unsafe(no_mangle)]pub extern "C" fn pair_size()->usize{generic_size::<Pair<u16>>()}
#[unsafe(no_mangle)]pub extern "C" fn pair_align()->usize{mem::align_of::<Pair<u16>>()}
#[unsafe(no_mangle)]pub extern "C" fn zero_size()->usize{mem::size_of::<[u64;0]>()}
#[unsafe(no_mangle)]pub extern "C" fn zero_align()->usize{mem::align_of::<[u64;0]>()}
"#;
const CLONE: &str = r#"
pub struct D(u8);
impl Clone for D{fn clone(&self)->Self{D(self.0)}}
#[unsafe(no_mangle)]pub extern "C" fn clone_value(x:u8)->u8{let d=D(x);let other=d.clone();other.0}
#[unsafe(no_mangle)]pub extern "C" fn clone_from_value(x:u8)->u8{let mut d=D(1);d.clone_from(&D(x));d.0}
"#;
const GLUE: &str = "#[lang=\"drop_glue\"]pub(crate) const unsafe fn drop_glue<T:PointeeSized>(_:&mut T)where T:[const]Destruct{}";
fn source(tail: &str) -> Result<String> {
    let foundation = crate::test_source::fixture(
        "pa31/tests/spec/source-header-transport/semantic-provider-qualified.rs",
    )?;
    Ok(format!("#![feature(intrinsics)]{foundation}{GLUE}{tail}"))
}
fn build(tail: &str, tag: &str) -> Result<(String, crate::lowir::program::Program)> {
    let input = source(tail)?;
    let report = crate::test_source::source_provider(&input, tag)?;
    let Analysis {
        mut facts,
        prepared,
    } = pipeline::analyze_source(&report)?;
    let program = crate::lower::instances::build_roots_prepared(
        &report,
        &mut facts,
        crate::lower::Roots {
            entry: None,
            exports: &[],
        },
        prepared,
    )?;
    Ok((input, program))
}
#[test]
fn actual_layout_initializers_and_nominal_clone_bodies_prepare_native_roots() -> Result {
    let (input, program) = build(&(LAYOUT.to_owned() + CLONE), "source_storage")?;
    for expected in [
        "scalar_size",
        "array_size",
        "pair_size",
        "pair_align",
        "zero_size",
        "zero_align",
        "clone_value",
        "clone_from_value",
    ] {
        assert_eq!(
            program
                .symbols
                .iter()
                .filter(|s| s.name == expected && s.body.is_some())
                .count(),
            1
        );
    }
    let folder = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../obj/parallel/all-attribute-selected-output-v1/native/source-storage");
    std::fs::create_dir_all(&folder)?;
    std::fs::write(folder.join("provider.rs"), input)?;
    crate::lowir::writer::write(
        &program,
        &mut std::fs::File::create(folder.join("provider.lowir"))?,
    )?;
    eprintln!(
        "source storage Layouts={} Catalog={} Resolution={} Package={}",
        size_of::<crate::abi::layout::Layouts>(),
        size_of::<crate::sema::compiler_items::Catalog>(),
        size_of::<crate::resolve::model::Resolution>(),
        size_of::<crate::resolve::package::Package>()
    );
    Ok(())
}
#[test]
fn structural_readiness_preserves_pending_fields_closedness_and_failed_work() -> Result {
    pending_field_publication()?;
    let mut types = crate::types::Store::default();
    let mut definitions = Definitions::default();
    let mut layouts = crate::abi::layout::Layouts::default();
    let item = ItemId(671);
    let ty = types.intern(crate::types::Kind::Adt(item, GenericArgs::EMPTY))?;
    let mut work = 0;
    let pending = layouts.storage_readiness(&types, &definitions, ty, &mut work, 100);
    assert!(pending.is_err());
    assert!(work > 0);
    assert!(layouts.get(ty).is_none());
    let fields = types.intern_list(&[
        TypeId::primitive(crate::types::Primitive::U8),
        TypeId::primitive(crate::types::Primitive::U16),
    ])?;
    definitions.insert(
        item,
        Aggregate::Struct,
        Repr {
            representation: crate::types::aggregate::Representation::C,
            ..Repr::default()
        },
        &[Variant {
            fields,
            discriminant: 0,
        }],
    )?;
    definitions.prepare(&mut types, ty)?;
    work = 0;
    layouts.storage_readiness(&types, &definitions, ty, &mut work, 100)?;
    assert_eq!(work, 3);
    let id = layouts.demand_bounded(&types, &definitions, ty, 100)?;
    let actual = layouts.at(id).ok_or("actual prepared nominal layout")?;
    assert_eq!((actual.size, actual.align), (4, 2));
    let cold = layouts.steps;
    work = 0;
    layouts.storage_readiness(&types, &definitions, ty, &mut work, 1)?;
    assert_eq!(work, 1);
    assert_eq!(layouts.steps, cold);
    types.intern(crate::types::Kind::Array {
        element: TypeId::primitive(crate::types::Primitive::U8),
        length: 37,
    })?;
    let prepared = layouts.len();
    work = 0;
    assert!(
        layouts
            .storage_readiness(&types, &definitions, ty, &mut work, 0)
            .is_err()
    );
    assert_eq!(work, 1);
    assert_eq!(layouts.len(), prepared);
    let parameter = types.intern_parameter(crate::types::parameters::Parameter {
        owner: ItemId(672),
        index: 0,
        kind: crate::types::parameters::ParameterKind::Type { sized: true },
    })?;
    let parameter = types.intern(crate::types::Kind::Parameter(parameter))?;
    work = 0;
    let open = layouts
        .storage_readiness(&types, &definitions, parameter, &mut work, 100)
        .err()
        .ok_or("open type accepted")?;
    assert!(open.contains("closed normalized type"));
    let report = crate::test_source::source_provider(&source("")?, "source_storage_budget")?;
    let mut facts = crate::sema::declarations::analyze(&report)?;
    let layouts_before = facts.layouts.len();
    facts.body_work.canonical_steps = crate::support::crates::MAX_COMPONENTS;
    let mut budget = Work {
        steps: crate::support::crates::MAX_COMPONENTS,
    };
    assert!(
        prepare_layout(
            &mut facts,
            TypeId::primitive(crate::types::Primitive::U16),
            &mut budget
        )
        .is_err()
    );
    assert_eq!(
        facts.body_work.canonical_steps,
        crate::support::crates::MAX_COMPONENTS + 1
    );
    assert_eq!(facts.layouts.len(), layouts_before);
    eprintln!(
        "source layout cold_steps={cold} warm_readiness=1 failed_attempt=1 actual_size=4 align=2"
    );
    Ok(())
}

fn pending_field_publication() -> Result {
    let mut types = crate::types::Store::default();
    let mut definitions = Definitions::default();
    let parent = ItemId(681);
    let child = ItemId(682);
    let child_type = types.intern(crate::types::Kind::Adt(child, GenericArgs::EMPTY))?;
    let root = types.intern(crate::types::Kind::Adt(parent, GenericArgs::EMPTY))?;
    let fields = types.intern_list(&[child_type])?;
    definitions.insert(
        parent,
        Aggregate::Struct,
        Repr::default(),
        &[Variant {
            fields,
            discriminant: 0,
        }],
    )?;
    let before = definitions.instantiation_steps();
    assert!(definitions.prepare(&mut types, root).is_err());
    assert!(
        definitions
            .prepare_storage_fields(&mut types, root)
            .is_err()
    );
    assert!(definitions.instantiation_steps() > before);
    let fields = types.intern_list(&[TypeId::primitive(crate::types::Primitive::U16)])?;
    definitions.insert(
        child,
        Aggregate::Struct,
        Repr::default(),
        &[Variant {
            fields,
            discriminant: 0,
        }],
    )?;
    assert!(definitions.prepare(&mut types, root).is_err());
    definitions.prepare_storage_fields(&mut types, root)?;
    definitions.prepare(&mut types, root)?;
    let mut layouts = crate::abi::layout::Layouts::default();
    let mut work = 0;
    layouts.storage_readiness(&types, &definitions, root, &mut work, 100)?;
    let id = layouts.demand_bounded(&types, &definitions, root, 100)?;
    assert_eq!(layouts.at(id).ok_or("prepared child layout")?.size, 2);
    Ok(())
}

#[test]
fn constant_layout_instantiates_new_nominal_fields_within_the_walk() -> Result {
    use crate::{
        sema::values::Evaluator,
        types::{Kind, Primitive, RegionId, arguments::Argument},
    };
    let report = crate::test_source::source_provider(
        &source("#[repr(u8)] enum Reply<T> { Value(T), Empty }")?,
        "constant_storage_instance",
    )?;
    let mut facts = pipeline::analyze_source(&report)?.facts;
    let owner = report
        .resolution
        .definitions
        .iter()
        .position(|d| report.package.names.get(d.name) == "Reply")
        .ok_or("missing enum declaration")?;
    let field = facts.types.intern(Kind::Reference {
        mutable: false,
        region: RegionId::STATIC,
        referent: TypeId::primitive(Primitive::Str),
    })?;
    let args = facts.types.intern_arguments(&[Argument::Type(field)])?;
    let reply = facts
        .types
        .intern(Kind::Adt(ItemId(u32::try_from(owner)?), args))?;
    let members = facts.types.intern_list(&[reply])?;
    let root = facts.types.intern(Kind::Tuple(members))?;
    let mut evaluator = Evaluator::new(&report, &mut facts);
    let before = evaluator.facts().aggregates.instantiation_steps();
    assert!(evaluator.storage_layout(root, 2).is_err());
    let facts = evaluator.facts();
    assert_eq!(facts.aggregates.instantiation_steps(), before);
    assert!(facts.aggregates.shape(&facts.types, reply).is_err());
    assert!(facts.layouts.get(root).is_none());

    let (layout, work) = evaluator.storage_layout(root, 100)?;
    assert_eq!((layout.size, layout.align), (24, 8));
    let facts = evaluator.facts();
    let substituted = facts.aggregates.instantiation_steps() - before;
    assert!(substituted > 0 && work > substituted);
    let reply_fields = facts
        .aggregates
        .shape(&facts.types, reply)?
        .variant(0)
        .ok_or("missing prepared reply variant")?
        .fields;
    assert_eq!(facts.types.list(reply_fields), Some([field].as_slice()));
    assert_eq!(evaluator.storage_layout(root, 1)?.1, 1);
    assert_eq!(
        evaluator.facts().aggregates.instantiation_steps(),
        before + substituted
    );
    Ok(())
}

#[test]
fn closed_projected_alignment_prepares_the_actual_stored_field() -> Result {
    for name in ["projection", "plain"] {
        let input = crate::test_source::fixture(&format!(
            "pa31/tests/spec/closed-projected-layout/{name}.rs"
        ))?;
        let report = crate::test_source::source_provider(&input, "atomic_layout")?;
        let capture = crate::sema::copy_trace::Capture::matching(&["normal-form selection:"])?;
        let mut facts = pipeline::analyze_source(&report)
            .inspect_err(|_| {
                if let Ok(rows) = capture.rows() {
                    for row in rows {
                        eprintln!("layout proof: {row}");
                    }
                }
            })?
            .facts;
        drop(capture);
        let owner = if name == "projection" {
            "Atomic"
        } else {
            "Plain"
        };
        let ty = closed_layout_type(&report, &mut facts, owner)?;
        assert_eq!(
            facts.layouts.get(ty).ok_or("missing reached layout")?.align,
            8
        );
        if name == "projection" {
            let raw = facts
                .aggregates
                .raw_shape(&facts.types, ty)?
                .variant(0)
                .ok_or("missing raw fields")?
                .fields;
            let normal = facts
                .aggregates
                .shape(&facts.types, ty)?
                .variant(0)
                .ok_or("missing normalized fields")?
                .fields;
            assert_ne!(raw, normal);
        }
        let recipes = facts.stored_field_work().recipes;
        let work = facts.body_work.canonical_steps;
        assert!(prepare_layout(&mut facts, ty, &mut Work::default())?.is_none());
        assert!(facts.body_work.canonical_steps > work);
        assert_eq!(facts.stored_field_work().recipes, recipes);
        assert_eq!(facts.layouts.get(ty).ok_or("missing warm layout")?.align, 8);
    }
    Ok(())
}

/// A callee's `SIZE` of a type whose projected field borrows from its
/// caller's body is laid out without the caller's lifetimes.
#[test]
fn caller_lifetimes_leave_a_callee_layout_closed() -> Result {
    let input =
        crate::test_source::fixture("pa31/tests/spec/closed-projected-layout/caller-regions.rs")?;
    let report = crate::test_source::source_provider(&input, "caller_regions")?;
    let Analysis {
        mut facts,
        prepared,
    } = pipeline::analyze_source(&report)?;
    let exports: Vec<_> = facts
        .functions
        .iter()
        .filter(|function| {
            report
                .package
                .names
                .get(report.resolution.definitions[function.definition.0 as usize].name)
                == "observed_size"
        })
        .map(|function| function.definition)
        .collect();
    assert_eq!(exports.len(), 1);
    crate::lower::instances::build_roots_prepared(
        &report,
        &mut facts,
        crate::lower::Roots {
            entry: None,
            exports: &exports,
        },
        prepared,
    )?;
    let item = |name: &str| -> Result<ItemId> {
        let definition = report
            .resolution
            .definitions
            .iter()
            .position(|definition| report.package.names.get(definition.name) == name)
            .ok_or("missing layout owner")?;
        Ok(ItemId(u32::try_from(definition)?))
    };
    let lifetime = facts
        .types
        .intern_arguments(&[crate::types::arguments::Argument::Lifetime(
            crate::types::RegionId::STATIC,
        )])?;
    let borrowed = facts
        .types
        .intern(crate::types::Kind::Adt(item("Borrowed")?, lifetime))?;
    let arguments = facts
        .types
        .intern_arguments(&[crate::types::arguments::Argument::Type(borrowed)])?;
    let held = facts
        .types
        .intern(crate::types::Kind::Adt(item("Held")?, arguments))?;
    assert_eq!(
        facts.layouts.get(held).ok_or("missing erased layout")?.size,
        16
    );
    Ok(())
}

fn closed_layout_type(
    report: &crate::resolve::expansion::Report,
    facts: &mut Declarations,
    owner: &str,
) -> Result<TypeId> {
    let definition = report
        .resolution
        .definitions
        .iter()
        .position(|definition| report.package.names.get(definition.name) == owner)
        .ok_or("missing layout owner")?;
    let arguments = if owner == "Atomic" {
        facts
            .types
            .intern_arguments(&[crate::types::arguments::Argument::Type(TypeId::primitive(
                crate::types::Primitive::U8,
            ))])?
    } else {
        GenericArgs::EMPTY
    };
    Ok(facts.types.intern(crate::types::Kind::Adt(
        ItemId(u32::try_from(definition)?),
        arguments,
    ))?)
}

#[test]
fn exhausted_layout_budget_stops_before_projected_fields_are_materialized() -> Result {
    let source =
        crate::test_source::fixture("pa31/tests/spec/closed-projected-layout/projection.rs")?;
    let declarations = source
        .split("pub fn closed_projection")
        .next()
        .ok_or("source declarations")?;
    let report = crate::test_source::source_provider(declarations, "layout_budget")?;
    let mut facts = pipeline::analyze_source(&report)?.facts;
    let ty = closed_layout_type(&report, &mut facts, "Atomic")?;
    assert!(facts.aggregates.shape(&facts.types, ty).is_err());
    assert!(facts.layouts.get(ty).is_none());
    facts.body_work.canonical_steps = crate::support::crates::MAX_COMPONENTS - 1;
    let mut budget = Work {
        steps: crate::support::crates::MAX_COMPONENTS - 1,
    };
    assert_eq!(
        prepare_layout(&mut facts, ty, &mut budget)
            .err()
            .ok_or("spent layout budget accepted")?,
        "source layout storage normalization work budget exceeded",
    );
    assert!(facts.aggregates.shape(&facts.types, ty).is_err());
    assert!(facts.layouts.get(ty).is_none());
    assert!(facts.body_work.canonical_steps > crate::support::crates::MAX_COMPONENTS);
    assert_eq!(
        prepare_layout(&mut facts, ty, &mut budget)
            .err()
            .ok_or("spent layout budget recovered")?,
        "source layout field preparation work budget exceeded",
    );
    Ok(())
}

#[test]
fn source_layout_work_depends_on_reached_types() -> Result {
    use crate::types::{Kind, Primitive};
    let report = crate::test_source::source_provider(&source("")?, "sparse_layout_state")?;
    let mut facts = crate::sema::declarations::analyze(&report)?;
    facts.layouts = crate::abi::layout::Layouts::default();
    let element = TypeId::primitive(Primitive::U16);
    for length in 1..=4096 {
        facts.types.intern(Kind::Array { element, length })?;
    }
    let remaining = 256;
    let mut budget = Work {
        steps: crate::support::crates::MAX_COMPONENTS - remaining,
    };
    assert!(prepare_layout(&mut facts, element, &mut budget)?.is_none());
    assert!(budget.remaining() > 0);

    // Only the ABI cache is under test for a high, isolated type identity.
    let array = facts.types.intern(Kind::Array {
        element,
        length: 8192,
    })?;
    let id = facts
        .layouts
        .demand_bounded(&facts.types, &facts.aggregates, array, 64)?;
    let layout = facts.layouts.at(id).ok_or("missing reached layout")?;
    assert_eq!((layout.size, layout.align), (16_384, 2));
    Ok(())
}

#[test]
fn warm_layout_queries_keep_one_budget_and_retain_unrelated_observations() -> Result {
    let report = crate::test_source::source_provider(&source("")?, "layout_observations")?;
    let mut facts = crate::sema::declarations::analyze(&report)?;
    let ty = TypeId::primitive(crate::types::Primitive::U16);
    let mut budget = Work::default();
    assert!(prepare_layout(&mut facts, ty, &mut budget)?.is_none());
    let cold = budget.steps;
    facts.body_work.canonical_steps += 8_047_612;
    let observed = facts.body_work.canonical_steps;
    assert!(prepare_layout(&mut facts, ty, &mut budget)?.is_none());
    assert!(budget.steps > cold);
    assert!(facts.body_work.canonical_steps > observed);
    assert_eq!(facts.layouts.get(ty).ok_or("warm layout missing")?.size, 2);
    budget.steps = crate::support::crates::MAX_COMPONENTS;
    let observed = facts.body_work.canonical_steps;
    assert_eq!(
        prepare_layout(&mut facts, ty, &mut budget)
            .err()
            .ok_or("spent provider budget accepted a warm layout")?,
        "source layout field preparation work budget exceeded",
    );
    assert_eq!(budget.steps, crate::support::crates::MAX_COMPONENTS + 1);
    assert_eq!(facts.body_work.canonical_steps, observed + 1);
    Ok(())
}
