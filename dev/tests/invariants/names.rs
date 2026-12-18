use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use super::*;
use crate::source::Source;

#[derive(Default)]
struct Provider {
    paths: HashMap<PathBuf, PathBuf>,
    files: HashMap<PathBuf, &'static str>,
    searched: Vec<PathBuf>,
    reads: Vec<PathBuf>,
}

impl SourceProvider for Provider {
    fn canonical_path(&mut self, requested: &Path) -> io::Result<Option<PathBuf>> {
        self.searched.push(requested.to_owned());
        Ok(self.paths.get(requested).cloned())
    }

    fn read(&mut self, canonical: &Path) -> io::Result<Vec<u8>> {
        self.reads.push(canonical.to_owned());
        Ok(self.files[canonical].as_bytes().to_vec())
    }
}

fn input(text: &str) -> std::result::Result<Input, String> {
    Ok(Input {
        requested: PathBuf::from("lib.rs"),
        canonical: Some(PathBuf::from("lib.rs")),
        source: Source::from_bytes(text.as_bytes().to_vec()).map_err(|err| format!("{err:?}"))?,
    })
}

#[test]
fn shared_source_keeps_requested_children_and_literal_ranges() -> std::result::Result<(), String> {
    let mut provider = Provider {
        paths: [
            ("a/shared.rs", "physical/shared.rs"),
            ("b/shared.rs", "physical/shared.rs"),
            ("a/nested.rs", "physical/a.rs"),
            ("b/nested.rs", "physical/b.rs"),
        ]
        .into_iter()
        .map(|(a, b)| (a.into(), b.into()))
        .collect(),
        files: [
            ("physical/a.rs", "pub const END: u8 = 1;"),
            ("physical/b.rs", "pub const END: u8 = 2;"),
            (
                "physical/shared.rs",
                r#"
                pub mod nested;
                pub const RAW: &str = "plain";
                pub const DECODED: &str = "a\n";
                pub const DECIMAL: f64 = 1_0.25;
            "#,
            ),
        ]
        .into_iter()
        .map(|(path, text)| (path.into(), text))
        .collect(),
        ..Provider::default()
    };
    let graph = resolve(
        input(
            r#"
            #[cfg(false)] mod absent;
            #[path="a/shared.rs"] mod a;
            #[path="b/shared.rs"] mod b;
            fn paths() { a::nested::END; b::nested::END; }
        "#,
        )?,
        &mut provider,
        &Options::default(),
    )
    .map_err(|err| err.message)?;
    assert_eq!(
        provider.reads,
        [
            PathBuf::from("physical/shared.rs"),
            PathBuf::from("physical/a.rs"),
            PathBuf::from("physical/b.rs"),
        ]
    );
    assert!(
        provider
            .searched
            .iter()
            .all(|path| !path.starts_with("absent.rs"))
    );
    assert_eq!(graph.modules.files.len(), 4);
    assert_eq!(graph.modules.records.len(), 5);
    assert_eq!(graph.modules.records[1].file, graph.modules.records[3].file);
    assert_ne!(
        graph.modules.records[1].scope,
        graph.modules.records[3].scope
    );
    let files: Vec<_> = graph
        .references
        .iter()
        .filter_map(|reference| {
            if reference.site.file.index() != 0 {
                return None;
            }
            match reference.target {
                Target::Def(id) => graph.def(id).site.map(|site| site.file.index()),
                _ => None,
            }
        })
        .collect();
    assert_eq!(files, [2, 3]);

    let shared = &graph.modules.files[1];
    let literals = &shared.arena.literals;
    assert_eq!(literals.metrics(), (3, 3, 7));
    for (id, expected) in [(0, &b"plain"[..]), (1, &b"a\n"[..])] {
        literals.with(&shared.source, id, |literal| {
            let crate::literal::Literal::String(_, bytes) = literal else {
                return Err("expected a shared string literal");
            };
            assert_eq!(&**bytes, expected);
            Ok(())
        })?;
    }
    literals.with(&shared.source, 2, |literal| {
        let crate::literal::Literal::Float { decimal, .. } = literal else {
            return Err("expected a shared float literal");
        };
        assert_eq!(decimal.spelling(), "10.25");
        Ok(())
    })?;
    Ok(())
}

#[test]
fn foreign_type_owns_no_members_and_reexports_keep_identity() -> std::result::Result<(), String> {
    let text = r#"
        pub mod ffi { unsafe extern "C" { pub type Opaque; pub type Other; } }
        pub use ffi::Opaque as Buffer;
        fn use_type(_: *const Buffer, _: *const ffi::Opaque) {}
    "#;
    let graph = resolve(input(text)?, &mut Provider::default(), &Options::default())
        .map_err(|err| err.message)?;
    let name = graph.names.find("Opaque").ok_or("missing Opaque name")?;
    let (index, foreign) = graph
        .definitions
        .iter()
        .enumerate()
        .find(|(_, def)| def.name == name)
        .ok_or("missing foreign type definition")?;
    assert_eq!(foreign.kind, Kind::ForeignType);
    assert!(foreign.members.is_none());
    assert!(graph.scope(foreign.scope).flags.has(ScopeFlags::EXTERN));
    assert_eq!(graph.extern_blocks.len(), 1);
    assert_eq!(graph.extern_blocks[0].0, foreign.scope);
    assert!(
        graph
            .references
            .iter()
            .all(|reference| matches!(reference.target, Target::Def(id) if id.index() == index))
    );
    assert_eq!(graph.references.len(), 2);
    let duplicate = "unsafe extern \"C\" { type X; } type X = u8;";
    assert!(matches!(
        resolve(input(duplicate)?, &mut Provider::default(), &Options::default()),
        Err(error) if error.message == "duplicate type name `X`"
    ));
    Ok(())
}

#[test]
fn missing_module_member_waits_on_its_expansion_owner() -> std::result::Result<(), String> {
    let text = "mod generated { make_items!(); } fn f() { generated::f(); }";
    let graph = resolve(input(text)?, &mut Provider::default(), &Options::default())
        .map_err(|err| err.message)?;
    assert_eq!(graph.expansions.len(), 1);
    assert_eq!(graph.references.len(), 1);
    assert!(
        matches!(graph.references[0].target, Target::PendingExpansion(scope) if scope == graph.expansions[0].scope)
    );
    Ok(())
}

#[test]
fn semantic_record_sizes() {
    use std::mem::size_of;
    println!(
        "definition={} scope={} slot={} slot-index={} reference={} work={}",
        size_of::<Definition>(),
        size_of::<Scope>(),
        size_of::<Slot>(),
        size_of::<SlotId>(),
        size_of::<Reference>(),
        size_of::<collect::Work>(),
    );
    assert_eq!(size_of::<SlotId>(), 4);
    assert_eq!(size_of::<Option<NameId>>(), 4);
}

#[test]
fn located_internal_errors_name_their_trigger() {
    let located = Error::internal_at(FileId::new(9), 77_414, "missing region facts");
    assert!(located.is_internal());
    assert_eq!(
        located.to_string(),
        "internal compiler error: file 9: 77414: missing region facts"
    );
    let unlocated = Error::internal("missing region facts");
    assert!(unlocated.is_internal());
    assert_eq!(
        unlocated.to_string(),
        "internal compiler error: missing region facts"
    );
}
