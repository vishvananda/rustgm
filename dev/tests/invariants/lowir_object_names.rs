use super::{Names, Program, Target};
use crate::lowir::{data::GlobalStorage, program::MemorySpan, vocabulary::Type};

#[test]
fn quoted_linker_names_do_not_rename_ordinary_symbols() -> Result<(), Box<dyn std::error::Error>> {
    let mut program = Program::default();
    let signature = program.signature(&[], Type::I32, false)?;
    let quoted = Target::Function(program.declare("bad-name".into(), signature, false)?);
    let plain = Target::Function(program.declare("rg.object.f.0.0".into(), signature, false)?);
    let unicode = Target::Function(program.declare("café".into(), signature, false)?);
    let global = Target::Global(program.declare_global(
        "space and \"quotes\"".into(),
        MemorySpan { bytes: 4, align: 4 },
        GlobalStorage::Readonly,
    )?);

    let names = Names::new(&program)?;
    assert_eq!(names.target(plain)?, "rg.object.f.0.0");
    assert_eq!(names.target(quoted)?, "rg.object.f.0.1");
    assert_eq!(names.target(unicode)?, "café");
    assert_eq!(names.target(global)?, "rg.object.g.0.0");

    let mut wire = Vec::new();
    crate::lowir::writer::write(&program, &mut wire)?;
    let wire = std::str::from_utf8(&wire)?;
    assert!(wire.contains("declare function @rg.object.f.0.1() -> i32 [object=\"bad-name\"]"));
    assert!(wire.contains("declare function @café() -> i32\n"));
    assert!(
        wire.contains(
            r#"declare global @rg.object.g.0.0 : obj<4x4> [storage=readonly] [object="space and \"quotes\""]"#
        )
    );
    Ok(())
}
