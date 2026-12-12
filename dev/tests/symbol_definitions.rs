//! Canonical declarations share one symbol and admit exactly one body.
use rustgm::lowir::{
    builder::Builder,
    data::GlobalStorage,
    program::{Binding, Function, Literal, Program, SignatureId, SymbolId, Terminator},
    vocabulary::Type,
};
#[test]
fn weak_declarations_merge_without_weakening_strong_names() -> Result<(), Box<dyn std::error::Error>>
{
    use rustgm::lowir::{data::Item, program::MemorySpan, writer};

    let mut program = Program::default();
    let span = MemorySpan { bytes: 1, align: 1 };
    let signature = program.signature(&[], Type::I32, false)?;
    let other = program.signature(&[], Type::I64, false)?;
    let weak = program.declare_weak_function("weak_fn".into(), signature)?;
    assert_eq!(
        program.declare_weak_function("weak_fn".into(), signature)?,
        weak
    );
    assert!(program.declare("weak_fn".into(), other, false).is_err());

    let forward = program.declare_weak_function("strong_fn".into(), signature)?;
    assert_eq!(
        program.declare("strong_fn".into(), signature, false)?,
        forward
    );
    assert_eq!(
        program.declare_weak_function("strong_fn".into(), signature)?,
        forward
    );

    let definition = program.declare_weak_function("defined_fn".into(), signature)?;
    program.define(definition, body(7)?)?;
    assert_eq!(
        program.declare_weak_function("defined_fn".into(), signature)?,
        definition
    );

    let storage = GlobalStorage::Readonly;
    let weak = program.declare_weak_global("weak_data".into(), span, storage)?;
    assert_eq!(
        program.declare_weak_global("weak_data".into(), span, storage)?,
        weak
    );
    assert!(
        program
            .declare_global("weak_data".into(), span, GlobalStorage::Writable)
            .is_err()
    );
    assert!(
        program
            .declare_weak_function("weak_data".into(), signature)
            .is_err()
    );

    let strong = program.declare_global("strong_data".into(), span, storage)?;
    assert_eq!(
        program.declare_weak_global("strong_data".into(), span, storage)?,
        strong
    );
    let upgraded = program.declare_weak_global("upgraded_data".into(), span, storage)?;
    assert_eq!(
        program.declare_global("upgraded_data".into(), span, storage)?,
        upgraded
    );

    let definition = program.declare_weak_global("defined_data".into(), span, storage)?;
    assert_eq!(
        program.global("defined_data".into(), span, storage)?,
        definition
    );
    program.initialize(definition, &[Item::Zero(1)])?;
    assert_eq!(
        program.declare_weak_global("defined_data".into(), span, storage)?,
        definition
    );

    let mut output = Vec::new();
    writer::write(&program, &mut output)?;
    let output = String::from_utf8(output)?;
    assert!(
        output
            .lines()
            .any(|line| line == "declare function @weak_fn() -> i32 [binding=weak]")
    );
    assert!(output.lines().any(
        |line| line == "declare global @weak_data : obj<1x1> [binding=weak, storage=readonly]"
    ));
    assert_eq!(output.matches("binding=weak").count(), 2);
    Ok(())
}

#[test]
fn private_functions_cannot_be_merged_with_external_declarations()
-> Result<(), Box<dyn std::error::Error>> {
    let mut program = Program::default();
    let signature = program.signature(&[], Type::I32, false)?;
    let id = program.internal_function("local".into(), signature)?;
    assert!(program.declare("local".into(), signature, false).is_err());
    assert!(
        program
            .internal_function("local".into(), signature)
            .is_err()
    );
    program.define(id, body(7)?)?;
    assert!(
        program
            .declare_weak_function("local".into(), signature)
            .is_err()
    );
    program.declare("export".into(), signature, false)?;
    assert!(
        program
            .internal_function("export".into(), signature)
            .is_err()
    );
    let mut output = Vec::new();
    rustgm::lowir::writer::write(&program, &mut output)?;
    assert!(String::from_utf8(output)?.contains("function @local() -> i32 [binding=internal]"));
    Ok(())
}

#[test]
fn internal_globals_never_share_external_or_local_definition_names()
-> Result<(), Box<dyn std::error::Error>> {
    use rustgm::lowir::{data::Item, program::MemorySpan, writer};

    let mut program = Program::default();
    let span = MemorySpan { bytes: 1, align: 1 };
    let storage = GlobalStorage::Readonly;
    let private = program.internal_global("private_cell".into(), span, storage)?;
    let external = program.declare_weak_global("external".into(), span, storage)?;
    for rejected in [
        program.internal_global("private_cell".into(), span, storage),
        program.declare_global("private_cell".into(), span, storage),
        program.declare_weak_global("private_cell".into(), span, storage),
        program.global("private_cell".into(), span, storage),
        program.internal_global("external".into(), span, storage),
    ] {
        assert_eq!(
            rejected,
            Err("LowIR internal global name conflicts with prior symbol")
        );
    }
    assert!(program.globals[private.0 as usize].items.is_none());
    assert_eq!(
        program.globals[external.0 as usize].native_binding(),
        Binding::Weak
    );
    assert_eq!(program.globals.len(), 2);
    program.initialize(private, &[Item::Zero(1)])?;
    let mut output = Vec::new();
    writer::write(&program, &mut output)?;
    let output = String::from_utf8(output)?;
    assert!(
        output.lines().any(|line| line
            == "global @private_cell : obj<1x1> [binding=internal, storage=readonly] = {")
    );
    assert!(
        output
            .lines()
            .any(|line| line
                == "declare global @external : obj<1x1> [binding=weak, storage=readonly]")
    );
    Ok(())
}

fn body(value: u128) -> Result<Function, &'static str> {
    let mut builder = Builder::default();
    let block = builder.block()?;
    builder.enter(block)?;
    let value = builder.integer(Type::I32, value)?;
    builder.terminate(Terminator::Return(Some(value)))?;
    builder.finish()
}
#[test]
fn aliases_share_the_first_declaration_and_body() -> Result<(), Box<dyn std::error::Error>> {
    for reverse in [false, true] {
        let mut program = Program::default();
        let signature = program.signature(&[Type::I32], Type::I32, false)?;
        let equal = program.signature(&[Type::I32], Type::I32, false)?;
        assert_ne!(signature, equal);
        let a = program.declare("ffi".into(), signature, false)?;
        let b = program.declare("ffi".into(), equal, false)?;
        assert_eq!(a, b);
        assert_eq!(program.symbols.len(), 1);
        assert_eq!(program.symbols[0].signature, signature);
        let (first, second) = if reverse { (b, a) } else { (a, b) };
        program.define(first, body(11)?)?;
        assert_eq!(
            program.define(second, body(22)?),
            Err("multiple function definitions for one LowIR symbol")
        );
        assert!(matches!(
            program.symbols[0]
                .body
                .as_ref()
                .and_then(|b| b.literals.first()),
            Some(Literal::Integer(11))
        ));
        assert_eq!(program.declare("ffi".into(), equal, false)?, a);
        let other = program.declare("other".into(), signature, false)?;
        assert_eq!(other, SymbolId(1));
        program.define(other, body(44)?)?;
    }
    Ok(())
}
#[test]
fn incompatible_declarations_leave_the_canonical_symbol_unchanged()
-> Result<(), Box<dyn std::error::Error>> {
    let mut program = Program::default();
    let signature = program.signature(&[Type::I32], Type::I32, false)?;
    let selected = program.declare("ffi".into(), signature, false)?;
    for (parameters, result, noreturn, entry) in [
        (vec![Type::I64], Type::I32, false, false),
        (vec![], Type::I32, false, false),
        (vec![Type::I32], Type::I64, false, false),
        (vec![Type::I32], Type::I32, true, false),
        (vec![Type::I32], Type::I32, false, true),
    ] {
        let incompatible = program.signature(&parameters, result, noreturn)?;
        assert_eq!(
            program.declare("ffi".into(), incompatible, entry),
            Err("incompatible LowIR symbol declarations")
        );
        assert_eq!(program.symbols.len(), 1);
        assert_eq!(program.symbols[0].signature, signature);
        assert!(!program.symbols[0].entry);
        assert!(program.symbols[0].body.is_none());
    }
    assert_eq!(
        program.declare("new".into(), SignatureId(u32::MAX), false),
        Err("invalid LowIR signature")
    );
    assert_eq!(program.declare("ffi".into(), signature, false)?, selected);
    assert_eq!(
        program.declare("new".into(), signature, false)?,
        SymbolId(1)
    );
    Ok(())
}
#[test]
fn invalid_definitions_do_not_change_bodies_or_canonical_names()
-> Result<(), Box<dyn std::error::Error>> {
    let mut program = Program::default();
    let signature = program.signature(&[], Type::I32, false)?;
    let selected = program.declare("ffi".into(), signature, false)?;
    assert_eq!(
        program.define(SymbolId(u32::MAX), body(1)?),
        Err("invalid LowIR definition symbol")
    );
    let noncanonical = program.declare("other".into(), signature, false)?;
    program.symbols[noncanonical.0 as usize].name = "ffi".into();
    assert_eq!(
        program.define(noncanonical, body(2)?),
        Err("noncanonical LowIR definition symbol")
    );
    program.symbols[0].name = "changed".into();
    assert_eq!(
        program.define(selected, body(3)?),
        Err("noncanonical LowIR definition symbol")
    );
    assert!(program.symbols.iter().all(|symbol| symbol.body.is_none()));
    program.symbols[0].name = "ffi".into();
    assert_eq!(program.declare("ffi".into(), signature, false)?, selected);
    program.define(selected, body(4)?)?;
    Ok(())
}

#[test]
fn function_and_storage_names_share_one_kind_checked_namespace()
-> Result<(), Box<dyn std::error::Error>> {
    use rustgm::lowir::program::MemorySpan;
    for global_first in [false, true] {
        let mut program = Program::default();
        let signature = program.signature(&[], Type::I32, false)?;
        let span = MemorySpan { bytes: 4, align: 4 };
        if global_first {
            let global = program.declare_global("shared".into(), span, GlobalStorage::Readonly)?;
            assert_eq!(
                program.declare("shared".into(), signature, false),
                Err("LowIR symbol kind conflicts with prior declaration")
            );
            assert!(program.symbols.is_empty());
            assert_eq!(
                program.global("shared".into(), span, GlobalStorage::Readonly)?,
                global
            );
            program.initialize(global, &[rustgm::lowir::data::Item::Zero(4)])?;
        } else {
            let function = program.declare("shared".into(), signature, false)?;
            assert_eq!(
                program.declare_global("shared".into(), span, GlobalStorage::Readonly),
                Err("LowIR symbol kind conflicts with prior declaration")
            );
            assert!(program.globals.is_empty());
            program.define(function, body(7)?)?;
        }
    }
    Ok(())
}
#[test]
fn storage_aliases_validate_before_upgrading_or_installing_data()
-> Result<(), Box<dyn std::error::Error>> {
    use rustgm::lowir::{
        data::{GlobalId, GlobalKind, Item},
        program::MemorySpan,
    };
    let mut program = Program::default();
    let span = MemorySpan { bytes: 8, align: 4 };
    let imported = program.declare_global("storage".into(), span, GlobalStorage::Readonly)?;
    for (incompatible, storage) in [
        (MemorySpan { bytes: 4, align: 4 }, GlobalStorage::Readonly),
        (MemorySpan { bytes: 8, align: 8 }, GlobalStorage::Readonly),
        (span, GlobalStorage::Writable),
    ] {
        assert_eq!(
            program.global("storage".into(), incompatible, storage),
            Err("incompatible LowIR global declarations")
        );
        assert_eq!(program.globals[0].kind, GlobalKind::Declaration);
        assert!(program.globals[0].items.is_none());
    }
    assert_eq!(
        program.initialize(imported, &[Item::Zero(8)]),
        Err("external LowIR global cannot have a local initializer")
    );
    assert_eq!(
        program.initialize(GlobalId(u32::MAX), &[Item::Zero(8)]),
        Err("invalid LowIR global identity")
    );
    assert!(program.data.is_empty());
    let definition = program.global("storage".into(), span, GlobalStorage::Readonly)?;
    assert_eq!(imported, definition);
    assert_eq!(
        program.initialize(definition, &[Item::Zero(9)]),
        Err("LowIR global initializer exceeds storage span")
    );
    assert!(program.data.is_empty());
    assert!(program.globals[0].items.is_none());
    program.initialize(definition, &[Item::Zero(8)])?;
    assert_eq!(
        program.initialize(imported, &[Item::Zero(4)]),
        Err("LowIR global initialized twice")
    );
    assert_eq!(program.data.len(), 1);
    assert_eq!(
        program.declare_global("storage".into(), span, GlobalStorage::Readonly)?,
        definition
    );
    assert_eq!(program.globals[0].kind, GlobalKind::Definition);
    assert_eq!(program.globals.len(), 1);
    Ok(())
}
