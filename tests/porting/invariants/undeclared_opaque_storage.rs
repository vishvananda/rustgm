//! An opaque application interned before its declaration waits for its own
//! identity during storage preparation and never fails another item.
type TestResult = Result<(), Box<dyn std::error::Error>>;

const CONTROLS: &str = "pa31/tests/spec/undeclared-opaque-storage";

/// Independently checked rustc outcomes: `None` accepts, otherwise the first
/// error this compiler reports for the rejected control.
const CASES: [(&str, Option<&str>); 4] = [
    ("declared-before-length", None),
    (
        "failed-before-length",
        Some("cannot infer an output lifetime from these parameters"),
    ),
    ("waiting-gat-argument", None),
    ("waiting-gat-mismatch", Some("incompatible types")),
];

#[test]
fn undeclared_opaque_applications_wait_during_storage_preparation() -> TestResult {
    for (name, expected) in CASES {
        let path = format!("{CONTROLS}/{name}.rs");
        let source = crate::test_source::fixture(&path)?;
        let report = crate::test_source::source_provider(&source, "opaque_storage")?;
        match (expected, crate::pipeline::analyze_source(&report)) {
            (None, Ok(_)) => {}
            (Some(message), Err(error)) => assert_eq!(error.message, message, "{path}"),
            (None, Err(error)) => return Err(format!("{path}: rejected: {error}").into()),
            (Some(message), Ok(_)) => return Err(format!("{path}: accepted, not {message}").into()),
        }
    }
    Ok(())
}

#[test]
fn opaque_probe_reuses_type_extent_but_observes_new_body_regions() -> TestResult {
    use super::Preparation;
    use crate::{
        resolve::unit::{FileId, NodeKey},
        sema::model::{BodyRegion, BodyRegionOrigin},
        types::{Kind, RegionId, TypeId},
    };

    let report = crate::test_source::resolve("", true)?;
    let mut facts = crate::sema::declarations::analyze(&report)?;
    let mut hidden = facts.types.intern(Kind::Reference {
        region: RegionId(5),
        mutable: false,
        referent: TypeId::UNIT,
    })?;
    for _ in 0..64 {
        let fields = facts.types.intern_list(&[hidden])?;
        hidden = facts.types.intern(Kind::Tuple(fields))?;
    }
    let mut preparation = Preparation::default();
    assert_eq!(facts.probe_first(&mut preparation, hidden)?, 6);
    let cold = preparation.steps;
    let source = NodeKey {
        file: FileId(0),
        node: report.package.unit(FileId(0)).configured.ast.root,
    };
    facts.body_regions.allocate_reserved(
        BodyRegion {
            body: source,
            source,
            origin: BodyRegionOrigin::Annotation,
        },
        1,
        8,
    )?;
    for _ in 0..16 {
        assert_eq!(facts.probe_first(&mut preparation, hidden)?, 9);
    }
    assert!(cold > 16);
    assert!(preparation.steps - cold <= 16);
    Ok(())
}
