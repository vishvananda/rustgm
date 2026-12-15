//! Real producer, shared sort and forest work stay bounded before publication.
use super::*;
use crate::{
    module_packets as test, sema::crates::authored_export::Stage, support::crates::generics as g,
};
use std::fmt::Write;
use test::Result;
#[test]
fn complete_module_costs_prepay_sort_forest_transactions_and_enclosing_layouts() -> Result {
    sorting_attempts()?;
    growth()?;
    shared_parents()?;
    callable_paths()?;
    let interface = test::exported(&test::fixture("restricted-provider")?)?;
    let (rows, attrs, modules) = test::raw(&interface)?;
    let mut exhausted = Work {
        steps: crates::MAX_COMPONENTS,
        ..Work::default()
    };
    assert!(
        g::Payload::from_source_module_contracts(
            interface.identity(),
            rows.clone(),
            attrs.clone(),
            modules.clone(),
            0,
            &mut exhausted
        )
        .is_err()
    );
    assert!(
        g::Payload::from_source_module_contracts(
            interface.identity(),
            rows,
            attrs,
            modules,
            0,
            &mut Work::default()
        )
        .is_ok()
    );
    // Version thirteen's associated definitions and enum tables share one
    // out-of-line box; raw rows pay its one pointer, frozen columns nothing.
    assert_eq!(size_of::<s::SourceRows>(), 792);
    assert_eq!(size_of::<s::Columns>(), 768);
    assert_eq!(size_of::<crate::resolve::package::Package>(), 256);
    // Inline import work adds one lineage pointer and nine usize counters,
    // plus the lineage ledger's admitted-byte grant (census batch 3).
    // Procedural-macro crates add two vectors: entry attributes and crate
    // names.
    assert_eq!(size_of::<crate::resolve::expansion::Report>(), 3152);
    assert_eq!(size_of::<s::TraitFlags>(), 2);
    println!(
        "v2 layouts ValidatedRows={} Payload={} Interface={} Columns={} SourceRows={} ModuleColumns={} ModuleRows={} Binding={} Domain={} ForestFrame={} Attributes={}",
        size_of::<s::ValidatedRows>(),
        size_of::<g::Payload>(),
        size_of::<crates::Interface>(),
        size_of::<s::Columns>(),
        size_of::<s::SourceRows>(),
        size_of::<ModuleContractColumns>(),
        size_of::<ModuleContractRows>(),
        size_of::<ModuleBindingRow>(),
        size_of::<TraitDomainRow>(),
        size_of::<module_index::Frame>(),
        size_of::<s::HeaderAttributeColumns>()
    );
    Ok(())
}
fn sorting_attempts() -> Result {
    for mut values in [Vec::<u32>::new(), vec![1]] {
        let before = values.clone();
        let mut failed = Work {
            steps: crates::MAX_COMPONENTS,
            ..Work::default()
        };
        assert!(
            super::super::binding_order::sort(&mut values, &mut failed, &mut 0, |a, b, w| {
                w.charge(1)?;
                Ok(a.cmp(b))
            })
            .is_err()
        );
        assert_eq!(failed.steps, crates::MAX_COMPONENTS + 1);
        assert_eq!(values, before);
        let mut fresh = Work::default();
        super::super::binding_order::sort(&mut values, &mut fresh, &mut 0, |a, b, w| {
            w.charge(1)?;
            Ok(a.cmp(b))
        })?;
        assert_eq!(fresh.steps, 1 + 4 * values.len());
    }
    Ok(())
}
fn growth() -> Result {
    let mut baseline = None;
    for width in [8_usize, 32, 128] {
        let mut source = crate::test_source::fixture(
            "pa31/tests/spec/source-functions-transport/minimal-provider.rs",
        )?;
        source.push_str("pub mod owner { pub trait T {} }\n");
        for i in 0..width {
            writeln!(&mut source, "pub use owner::T as Alias_{i};")?;
        }
        let report = crate::test_source::source_provider(&source, "domain_growth")?;
        let crate::pipeline::Analysis { mut facts, .. } = crate::pipeline::analyze_source(&report)?;
        let identity = report
            .package
            .source_core()
            .ok_or("provider")?
            .provider
            .clone();
        let mut stage = Stage::begin_module_contracts(&report, &mut facts, &identity)?;
        let names = stage.module_contract_rows(&report, &facts)?;
        let observed = stage.work();
        assert_eq!(names.rows().namespace.bindings.len(), 9 + width);
        assert!(
            observed.scratch_bytes
                >= 2 * names.rows().namespace.bindings.len() * size_of::<usize>()
        );
        let interface = test::exported(&source)?;
        let payload = interface.generic_payload().ok_or("payload")?;
        if let Some((declarations, steps, bytes)) = baseline {
            assert_eq!(stage.rows.declarations.len(), declarations);
            assert!(observed.steps <= steps + (width - 8) * 256);
            assert!(payload.retained_bytes() <= bytes + (width - 8) * 512 + 4096);
        } else {
            baseline = Some((
                stage.rows.declarations.len(),
                observed.steps,
                payload.retained_bytes(),
            ));
        }
        println!(
            "v2 alias width={width} emitterSteps={} retained={} peak={} sortScratch={}",
            observed.steps,
            payload.retained_bytes(),
            payload.peak_bytes(),
            observed.scratch_bytes
        );
    }
    Ok(())
}
fn shared_parents() -> Result {
    for width in [8_usize, 32, 128] {
        let mut source = crate::test_source::fixture(
            "pa31/tests/spec/source-functions-transport/minimal-provider.rs",
        )?;
        for depth in 0..32 {
            writeln!(&mut source, "pub mod d{depth} {{")?;
        }
        for i in 0..width {
            writeln!(&mut source, "pub fn f{i}<T>(x:T)->T {{x}}")?;
        }
        source.push_str(&"}".repeat(32));
        let interface = test::exported(&source)?;
        let (rows, _, _) = test::raw(&interface)?;
        let mut header_work = Work::default();
        let headers = HeaderIndex::new(&rows, 0, &mut header_work)?;
        let mut work = Work::default();
        let _index = module_index::ModuleIndex::new(&rows, &headers, &mut work)?;
        assert!(work.steps <= rows.declarations.len() * 16 + 8);
        println!(
            "v2 sharedParent depth32 functions={width} declarations={} forestSteps={} scratch={}",
            rows.declarations.len(),
            work.steps,
            module_index::scratch_bytes(rows.declarations.len())
        );
    }
    Ok(())
}

fn callable_paths() -> Result {
    let interface = test::roundtrip(&test::fixture("nested-call-provider")?)?;
    let (rows, _, modules) = test::raw(&interface)?;
    let start = rows
        .functions
        .iter()
        .find(|h| rows.declarations[h.declaration.0 as usize].name.as_deref() == Some("nested"))
        .ok_or("actual nested callable")?
        .declaration;
    let root = modules.namespace.root;
    let alias = modules
        .namespace
        .bindings
        .iter()
        .find(|b| b.name == "renamed")
        .ok_or("actual alias")?;
    assert_eq!(alias.target.declaration, start);
    for target in [start, alias.target.declaration] {
        let mut work = Work::default();
        let path = s::callable_path(&rows.declarations, root, target, |n| work.charge(n), |e| e)?;
        let bound = path.storage_bound();
        let scratch = std::mem::size_of_val(&path);
        let names = path.materialize()?;
        assert_eq!(names, ["api", "nested"]);
        assert!(
            names.capacity() * size_of::<String>()
                + names.iter().map(String::capacity).sum::<usize>()
                <= bound
        );
        assert_eq!(work.steps, 65 + 3 + 2 * (3 + 6));
        println!(
            "canonical callable path scratch={scratch} steps={} outputBound={bound}",
            work.steps
        );
    }
    let mut exhausted = Work {
        steps: crates::MAX_COMPONENTS,
        ..Work::default()
    };
    assert!(
        s::callable_path(
            &rows.declarations,
            root,
            start,
            |n| exhausted.charge(n),
            |e| e
        )
        .is_err()
    );
    assert_eq!(exhausted.steps, crates::MAX_COMPONENTS + 1);
    let parent = rows.declarations[start.0 as usize]
        .definition
        .parent
        .ok_or("actual module")?;
    for case in 0..5 {
        let mut bad = rows.clone();
        let selected_root = if case == 0 { parent } else { root };
        match case {
            1 => bad.declarations[parent.0 as usize].definition.parent = Some(parent),
            2 => bad.declarations[parent.0 as usize].name = None,
            3 => {
                bad.declarations[parent.0 as usize].definition.kind =
                    s::DefinitionKind::TypeParameter;
            }
            4 => bad.declarations[start.0 as usize].definition.kind = s::DefinitionKind::SelfType,
            _ => {}
        }
        assert!(
            s::callable_path(
                &bad.declarations,
                selected_root,
                start,
                |_| Ok::<_, &'static str>(()),
                |e| e
            )
            .is_err(),
            "path opponent {case}"
        );
    }
    callable_depths()?;
    Ok(())
}
fn callable_depths() -> Result {
    for depth in [63, 64] {
        let mut source = crate::test_source::fixture(
            "pa31/tests/spec/source-functions-transport/minimal-provider.rs",
        )?;
        for i in 0..depth {
            writeln!(&mut source, "pub mod depth_{i} {{")?;
        }
        source.push_str("pub fn end<T>(x:T)->T{x}");
        source.push_str(&"}".repeat(depth));
        let produced = test::exported(&source);
        if depth == 64 {
            let Err(error) = produced else {
                return Err("over-depth actual source unexpectedly published".into());
            };
            assert!(error.to_string().contains("depth"), "{error}");
            continue;
        }
        let (rows, _, modules) = test::raw(&produced?)?;
        let start = rows
            .functions
            .iter()
            .find(|h| rows.declarations[h.declaration.0 as usize].name.as_deref() == Some("end"))
            .ok_or("actual depth function")?
            .declaration;
        let mut work = Work::default();
        let path = s::callable_path(
            &rows.declarations,
            modules.namespace.root,
            start,
            |n| work.charge(n),
            |e| e,
        )?
        .materialize()?;
        assert_eq!(path.len(), 64);
        assert_eq!(path.first().map(String::as_str), Some("depth_0"));
        assert_eq!(path.last().map(String::as_str), Some("end"));
        println!(
            "canonical actual depth={depth} path={} steps={}",
            path.len(),
            work.steps
        );
    }
    Ok(())
}

#[test]
fn per_module_canonicalize_scales_without_prefix_amplification() -> Result {
    let prefix = "_mm512_maskz_fmaddsub_round_ps_very_long_shared_prefix_";
    let mut rows = ModuleContractRows {
        namespace: ModuleNamespace {
            root: DeclarationRef(0),
            modules: Vec::new(),
            bindings: Vec::new(),
        },
        domains: Vec::new(),
    };
    for module in 1_u32..=8 {
        for i in (0_u32..32).rev() {
            rows.namespace.bindings.push(ModuleBindingRow {
                module: DeclarationRef(module),
                name: format!("{prefix}{i:04}"),
                namespace: Namespace::Value,
                target: s::DeclarationAddress {
                    artifact: s::ArtifactRef(0),
                    declaration: DeclarationRef(module * 100 + i),
                },
                visibility: ModuleVisibility::Public,
                source: BindingSource::Import,
                source_site: 0,
            });
        }
    }
    let mut work = Work::default();
    rows.canonicalize(&mut work, |_, _| {})?;
    for pair in rows.namespace.bindings.windows(2) {
        assert_eq!(
            compare(&pair[0], &pair[1], &mut Work::default())?,
            Ordering::Less
        );
    }
    // 256 bindings across 8 modules: ~32 per module, independent of 55-byte prefix length.
    assert!(
        work.steps < 8_000,
        "unexpected canonicalize work: {}",
        work.steps
    );

    let mut duplicate = rows.clone();
    duplicate
        .namespace
        .bindings
        .push(duplicate.namespace.bindings[0].clone());
    assert!(
        duplicate
            .canonicalize(&mut Work::default(), |_, _| {})
            .is_err()
    );

    let mut scrambled = rows;
    scrambled.namespace.bindings.reverse();
    scrambled.canonicalize(&mut Work::default(), |_, _| {})?;
    for pair in scrambled.namespace.bindings.windows(2) {
        assert_eq!(
            compare(&pair[0], &pair[1], &mut Work::default())?,
            Ordering::Less
        );
    }
    Ok(())
}
