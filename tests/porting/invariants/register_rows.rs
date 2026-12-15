//! Version thirteen's assembly rows re-validate from the provider's own
//! exported rows before any proof. Every forged row is rejected by name, the
//! columns cost affine work in their size, asm-free bodies allocate none, and
//! the IR and row widths stay pinned.
use crate::{
    lower::instances::SourcePublication,
    module_packets::{Result, exported_profile, raw},
    support::{
        constness::Constness,
        crates::{
            self,
            generics::{self as g, source as s},
        },
        initial_assembly as profile,
    },
};
use std::fmt::Write as _;

const PROVIDER: &str = "pa42/tests/spec/asm-transport/provider.rs";
const MARKER: &str = "// Authored asm transport section.\n";
const MALFORMED: &str = "source assembly placeholder is malformed";
const COUNTS: [usize; 3] = [8, 16, 32];

// The site replaces the instruction's node key and the payload's origin
// widens to a body origin; value rows keep their widths.
const _: [(); 24] = [(); size_of::<crate::body::assembly::Instruction>()];
const _: [(); 112] = [(); size_of::<crate::body::assembly::Payload>()];
const _: [(); 20] = [(); size_of::<s::ValueKind>()];
const _: [(); 24] = [(); size_of::<s::Value>()];
// 400 bytes at 28e2b19fb, plus one cold column pointer.
const _: [(); 408] = [(); size_of::<s::Original>()];

fn stage(
    interface: &crates::Interface,
    rows: s::SourceRows,
    work: &mut g::Work,
) -> Result<std::result::Result<g::Payload, &'static str>> {
    let descriptor = interface.source_descriptor().ok_or("actual descriptor")?;
    let (_, attributes, modules) = raw(interface)?;
    Ok(g::Payload::from_source_module_bodies(
        interface.identity(),
        rows,
        attributes,
        modules,
        descriptor.availability()?.clone(),
        0,
        work,
    ))
}
fn v14_error(interface: &crates::Interface, rows: s::SourceRows) -> Result<Option<&'static str>> {
    let (_, attributes, modules) = raw(interface)?;
    let descriptor = interface.source_descriptor().ok_or("actual descriptor")?;
    Ok(g::Payload::from_source_module_body_operations(
        interface.identity(),
        rows,
        attributes,
        modules,
        descriptor.availability()?.clone(),
        0,
        &mut g::Work::default(),
    )
    .err())
}
fn decoded(source: &str, tag: &str) -> Result<(crates::Interface, usize)> {
    let interface = exported_profile(source, SourcePublication::ModuleBodies, tag)?;
    let bytes = crates::encode(&interface)?;
    let decoded = crates::decode(&bytes)?;
    assert_eq!(crates::encode(&decoded)?, bytes);
    Ok((decoded, bytes.len()))
}
/// The one original whose first template starts with `prefix`.
fn original(rows: &s::SourceRows, prefix: &str) -> Result<usize> {
    let found: Vec<usize> = (0..rows.originals.len())
        .filter(|&index| {
            rows.originals[index]
                .assembly
                .as_deref()
                .and_then(|columns| columns.templates.first())
                .is_some_and(|template| template.text.starts_with(prefix))
        })
        .collect();
    let [index] = *found.as_slice() else {
        return Err(format!("{} originals start with {prefix:?}", found.len()).into());
    };
    Ok(index)
}
/// The one assembly value of an original, as `(value, argument)`.
fn invocation(original: &s::Original) -> Result<(usize, usize)> {
    let found: Vec<(usize, usize)> = original
        .values
        .iter()
        .enumerate()
        .filter_map(|(index, value)| match value.kind {
            s::ValueKind::Assembly { arguments, .. } => Some((index, arguments.start as usize)),
            _ => None,
        })
        .collect();
    let [only] = *found.as_slice() else {
        return Err("one assembly value".into());
    };
    Ok(only)
}
fn columns(original: &mut s::Original) -> &mut s::Assembly {
    original.assembly.get_or_insert_default()
}
/// `tagged`'s one template rewritten to `text`, its placeholder at 3..6.
fn commented(rows: &mut s::SourceRows, text: &str) -> Option<()> {
    let tagged = original(rows, "# ").ok()?;
    let columns = columns(&mut rows.originals[tagged]);
    let first = columns.templates[0].pieces.start as usize;
    columns.templates[0].text = text.into();
    let piece = &mut columns.pieces[first];
    (piece.start, piece.end) = (3, 6);
    Some(())
}
type Forgery = fn(&mut s::SourceRows, usize, (usize, usize)) -> Option<()>;
/// Each forgery of `store` (or `tagged`, for rows 10, 23 and 24) and its
/// rejection.
const FORGED: [(&str, Forgery, &str); 15] = [
    (
        "4 xmm class on a pointer",
        |rows, store, _| {
            columns(&mut rows.originals[store]).operands[0].class = s::AssemblyClass::Vector;
            Some(())
        },
        profile::XMM,
    ),
    (
        "8 late input",
        |rows, store, _| {
            columns(&mut rows.originals[store]).operands[0].late = true;
            Some(())
        },
        "source assembly input cannot be late",
    ),
    (
        "11 piece outside its text",
        |rows, store, _| {
            let columns = columns(&mut rows.originals[store]);
            let length = u32::try_from(columns.templates[0].text.len()).ok()?;
            columns.pieces[0].end = length + 1;
            Some(())
        },
        MALFORMED,
    ),
    (
        "12 out-of-order pieces",
        |rows, store, _| {
            let columns = columns(&mut rows.originals[store]);
            columns.pieces.push(columns.pieces[0]);
            columns.templates[0].pieces.end += 1;
            Some(())
        },
        MALFORMED,
    ),
    (
        "13 piece names a missing operand",
        |rows, store, _| {
            columns(&mut rows.originals[store]).pieces[0].operand = 1;
            Some(())
        },
        MALFORMED,
    ),
    (
        "15 two values name one instruction",
        |rows, store, (value, _)| {
            let original = &mut rows.originals[store];
            let copy = original.values[value];
            if original.values.len() == value + 1 {
                original.values.push(copy);
            } else {
                let last = original.values.len() - 1;
                original.values[last].kind = copy.kind;
            }
            Some(())
        },
        "source assembly ordinal leaves its value order",
    ),
    (
        "16 column longer than its values",
        |rows, store, _| {
            let columns = columns(&mut rows.originals[store]);
            let mut extra = columns.instructions[0];
            extra.templates = g::Range { start: 1, end: 1 };
            extra.operands = g::Range { start: 1, end: 1 };
            columns.instructions.push(extra);
            Some(())
        },
        "source assembly column differs from its assembly values",
    ),
    (
        "17 inputs differ from arguments",
        |rows, store, (value, _)| {
            columns(&mut rows.originals[store]).operands[0].input =
                Some(u32::try_from(value).ok()?);
            Some(())
        },
        "assembly input order differs from retained operands",
    ),
    (
        "18 operand type differs from its input",
        |rows, store, _| {
            let original = &mut rows.originals[store];
            let result = original.result;
            columns(original).operands[0].ty = Some(result);
            Some(())
        },
        "assembly input type differs from retained operand",
    ),
    (
        "19 argument and input name the asm itself",
        |rows, store, (value, argument)| {
            let original = &mut rows.originals[store];
            let value = u32::try_from(value).ok()?;
            original.arguments[argument] = value;
            columns(original).operands[0].input = Some(value);
            Some(())
        },
        "source value recipe is cyclic, forward or unknown",
    ),
    (
        "20 constant context on both sides",
        |rows, store, _| {
            let declaration = rows.originals[store].declaration;
            rows.originals[store].context = s::CallContext::ConstDefinition;
            rows.functions
                .iter_mut()
                .find(|header| header.declaration == declaration)?
                .constness = Constness::Const;
            Some(())
        },
        profile::CONSTANT,
    ),
    (
        "21 template ranges leave their column",
        |rows, store, _| {
            columns(&mut rows.originals[store]).instructions[0].templates =
                g::Range { start: 0, end: 0 };
            Some(())
        },
        "source assembly template ranges do not partition their column",
    ),
    (
        "10 unsafe-function context in a safe function",
        |rows, _, _| {
            let tagged = original(rows, "# ").ok()?;
            columns(&mut rows.originals[tagged]).instructions[0].safety =
                s::CallSafety::UnsafeFunction;
            Some(())
        },
        "source inline assembly has no matching unsafe context",
    ),
    (
        "23 block comment in tagged's template",
        |rows, _, _| commented(rows, "/* {p} */"),
        profile::COMMENT,
    ),
    (
        "24 line comment in tagged's template",
        |rows, _, _| commented(rows, "// {p}"),
        profile::COMMENT,
    ),
];
#[test]
fn provider_assembly_rows_restage_and_forged_rows_reject_by_name() -> Result {
    let source = crate::test_source::fixture(PROVIDER)?;
    let (interface, _) = decoded(&source, "asm_transport")?;
    let (rows, _, _) = raw(&interface)?;
    stage(&interface, rows.clone(), &mut g::Work::default())??;
    let store = original(&rows, "mov ")?;
    let bump = original(&rows, "add ")?;
    let tagged = original(&rows, "# ")?;
    assert_eq!(
        columns(&mut rows.originals[bump].clone()).instructions[0].safety,
        s::CallSafety::UnsafeFunction
    );
    assert_eq!(
        rows.originals[bump]
            .assembly
            .as_deref()
            .map(|columns| columns.templates.len()),
        Some(2)
    );
    assert_ne!(tagged, store);
    // Asm-free bodies allocate no assembly columns.
    for original in &rows.originals {
        let assembly = original
            .values
            .iter()
            .any(|value| matches!(value.kind, s::ValueKind::Assembly { .. }));
        assert_eq!(original.assembly.is_some(), assembly);
    }
    let site = invocation(&rows.originals[store])?;
    for (label, forge, expected) in FORGED {
        let mut forgery = rows.clone();
        forge(&mut forgery, store, site).ok_or(label)?;
        let staged = stage(&interface, forgery, &mut g::Work::default())?;
        assert_eq!(staged.err(), Some(expected), "row {label}");
    }
    Ok(())
}
/// The frozen foundation and one generic body with `count` zero-padded
/// pointer inputs, each used by its own `#` comment template (`/* */` until
/// the comment fence).
fn family(provider: &str, count: usize) -> Result<String> {
    let foundation = provider.split(MARKER).next().ok_or("foundation")?;
    let mut parameters = String::new();
    let mut templates = String::new();
    let mut operands = String::new();
    for index in 0..count {
        write!(parameters, "a{index:03}: *mut u32, ")?;
        write!(templates, "\"# {{a{index:03}}}\", ")?;
        write!(operands, "a{index:03} = in(reg) a{index:03}, ")?;
    }
    Ok(format!(
        "{foundation}// Generated assembly scaling body.\npub fn wide<T>({parameters}) {{ unsafe {{ crate::arch::asm!({templates}{operands}options(nostack)) }} }}\n"
    ))
}
/// The packet's bytes and the restage's charged work.
fn measured(provider: &str, count: usize) -> Result<[usize; 2]> {
    let (interface, bytes) = decoded(&family(provider, count)?, "asm_scaling")?;
    let (rows, _, _) = raw(&interface)?;
    let index = original(&rows, "# {a000}")?;
    let columns = rows.originals[index].assembly.as_deref().ok_or("columns")?;
    assert_eq!(
        (columns.templates.len(), columns.operands.len()),
        (count, count)
    );
    let mut work = g::Work::default();
    stage(&interface, rows, &mut work)??;
    Ok([bytes, work.steps])
}
#[test]
fn assembly_columns_cost_affine_bytes_and_validation_work() -> Result {
    let provider = crate::test_source::fixture(PROVIDER)?;
    let mut observed = Vec::with_capacity(COUNTS.len());
    for count in COUNTS {
        observed.push(measured(&provider, count)?);
    }
    eprintln!("assembly operands {COUNTS:?}: {observed:?}");
    let [small, middle, large] = <[[usize; 2]; 3]>::try_from(observed).map_err(|_| "counts")?;
    let first = middle[0] - small[0];
    assert!(first > 0, "packet bytes did not grow: {small:?} {middle:?}");
    assert_eq!(
        large[0] - middle[0],
        2 * first,
        "packet bytes: {small:?} {middle:?} {large:?}"
    );
    // Cache and allocation thresholds need not replay identical debits. Keep
    // the original doubling factor as an upper bound on total validation work.
    for (before, after) in [(small[1], middle[1]), (middle[1], large[1])] {
        assert!(
            after <= 2 * before,
            "validation work: {small:?} {middle:?} {large:?}"
        );
    }
    Ok(())
}

#[test]
fn integer_outputs_keep_exact_effect_place_type_and_version_boundaries() -> Result {
    let foundation = crate::test_source::fixture(PROVIDER)?;
    let (foundation, _) = foundation.split_once(MARKER).ok_or("assembly foundation")?;
    let source = format!(
        "{foundation} impl Clone for u64{{fn clone(&self)->Self{{*self}}}}impl Copy for u64{{}} pub fn integer<T>(mut value:u64)->u64{{unsafe{{crate::arch::asm!(\"add {{value}}, 1\",value=inout(reg)value,options(nomem,nostack));}}value}} pub fn returns<T>(){{unsafe{{crate::arch::asm!(\"nop\");}}}}"
    );
    let interface = exported_profile(
        &source,
        SourcePublication::ModuleBodyOperations,
        "integer_assembly",
    )?;
    let bytes = crates::encode(&interface)?;
    let decoded = crates::decode(&bytes)?;
    assert_eq!(crates::encode(&decoded)?, bytes);
    let (rows, _, _) = raw(&decoded)?;
    let index = original(&rows, "add ")?;
    let body = &rows.originals[index];
    let output = body
        .values
        .iter()
        .position(|value| matches!(value.kind, s::ValueKind::AssemblyOutput { .. }))
        .ok_or("actual output node")?;
    assert!(
        body.assembly.as_deref().ok_or("actual assembly")?.operands[0]
            .output
            .place()
            .is_some()
    );
    for forge in 0..11 {
        let mut forged = rows.clone();
        let body = &mut forged.originals[index];
        match forge {
            0 => columns(body).operands[0].output = s::AssemblyDestination::None,
            1 => {
                columns(body).operands[0].output =
                    s::AssemblyDestination::Place(s::Place::Local(u32::MAX));
            }
            2 => {
                body.values[output].kind = s::ValueKind::AssemblyOutput {
                    effect: 0,
                    operand: u32::MAX,
                }
            }
            3 => body.values[output].ty = g::TypeRef(u32::MAX),
            4 => body.values[output].kind = s::ValueKind::Unit,
            5 => columns(body).operands[0].output = s::AssemblyDestination::Discard,
            6 => columns(body).instructions[0].options |= profile::RAW,
            7 | 8 => {
                let operand = &mut columns(body).operands[0];
                operand.class = if forge == 7 {
                    s::AssemblyClass::Immediate
                } else {
                    s::AssemblyClass::FunctionSymbol
                };
                operand.output = s::AssemblyDestination::None;
            }
            9 => columns(body).instructions[0].options |= profile::CLOBBER_SYSV,
            _ => columns(body).operands[0].ty = None,
        }
        let error = v14_error(&decoded, forged)?;
        match forge {
            7 => assert_eq!(
                error,
                Some("source assembly const operand requires an actual integer constant")
            ),
            8 => assert_eq!(
                error,
                Some("source assembly sym operand requires its actual function item")
            ),
            9 => assert_eq!(
                error,
                Some("clobber_abi requires explicit register outputs")
            ),
            10 => assert_eq!(
                error,
                Some("source assembly operand has an invalid type for its destination")
            ),
            _ => assert!(error.is_some(), "forgery {forge}"),
        }
    }
    let mut forged = rows.clone();
    let returning = original(&rows, "nop")?;
    columns(&mut forged.originals[returning]).instructions[0].options |= profile::NORETURN;
    assert_eq!(
        v14_error(&decoded, forged)?,
        Some("source noreturn assembly does not end its block")
    );
    let old = exported_profile(&source, SourcePublication::ModuleBodies, "integer_old");
    assert!(
        old.err()
            .ok_or("v13 must refuse")?
            .to_string()
            .contains("nomem option")
    );
    Ok(())
}

#[test]
fn assembly_labels_keep_their_actual_selector_dispatch() -> Result {
    let foundation = crate::test_source::fixture(PROVIDER)?;
    let (foundation, _) = foundation.split_once(MARKER).ok_or("assembly foundation")?;
    let labels = crate::test_source::fixture("pa42/tests/spec/source-fixed-registers/labels.rs")?;
    let source = format!(
        "#![feature(asm_goto_with_outputs)]\n{foundation}\nimpl Clone for u32{{fn clone(&self)->Self{{*self}}}}impl Copy for u32{{}}\n{labels}"
    );
    let interface = exported_profile(&source, SourcePublication::ModuleBodyOperations, "labels")?;
    let decoded = crates::decode(&crates::encode(&interface)?)?;
    let (mut rows, _, _) = raw(&decoded)?;
    let index = original(&rows, "cmp {value:e}, 23")?;
    let body = &mut rows.originals[index];
    let comparison = body
        .values
        .iter_mut()
        .find_map(|value| match &mut value.kind {
            s::ValueKind::Binary { operator, .. } if *operator == s::BinaryOperator::Equal => {
                Some(operator)
            }
            _ => None,
        })
        .ok_or("actual label comparison")?;
    *comparison = s::BinaryOperator::NotEqual;
    assert_eq!(
        v14_error(&decoded, rows)?,
        Some("source assembly label has no matching control edge")
    );
    Ok(())
}

#[test]
fn unwinding_assembly_requires_its_actual_cleanup_edge() -> Result {
    let foundation = crate::test_source::fixture(PROVIDER)?;
    let (foundation, _) = foundation.split_once(MARKER).ok_or("assembly foundation")?;
    let unwind =
        crate::test_source::fixture("pa42/tests/spec/source-fixed-registers/census-unwind.rs")?;
    let source = format!("#![feature(asm_unwind)]\n{foundation}\nuse crate::arch::asm;\n{unwind}");
    let interface = exported_profile(
        &source,
        SourcePublication::ModuleBodyOperations,
        "unwinding",
    )?;
    let bytes = crates::encode(&interface)?;
    let decoded = crates::decode(&bytes)?;
    assert_eq!(crates::encode(&decoded)?, bytes);
    let (rows, _, _) = raw(&decoded)?;
    assert_eq!(v14_error(&decoded, rows.clone())?, None);
    let index = original(&rows, "nop")?;
    let mut missing_bit = rows.clone();
    columns(&mut missing_bit.originals[index]).instructions[0].options &= !profile::MAY_UNWIND;
    assert_eq!(
        v14_error(&decoded, missing_bit)?,
        Some("source cleanup edge has no matching unwinding assembly"),
    );
    let mut missing_exit = rows;
    let body = &mut missing_exit.originals[index];
    let (block, cleanup) = body
        .blocks
        .iter()
        .zip(0_u32..)
        .find_map(|(block, index)| match block.terminator {
            g::Terminator::Unwind { cleanup, .. } => Some((index, cleanup)),
            _ => None,
        })
        .ok_or("actual cleanup edge")?;
    let exit = g::Location::Edge {
        block,
        target: cleanup,
    };
    body.exits.retain(|row| row.location != exit);
    assert_eq!(
        v14_error(&decoded, missing_exit)?,
        Some("source assembly cleanup lacks its complete scope exit"),
    );
    Ok(())
}

fn fixed_provider() -> Result<crates::Interface> {
    let foundation = crate::test_source::fixture(PROVIDER)?;
    let (foundation, _) = foundation.split_once(MARKER).ok_or("assembly foundation")?;
    let original = crate::test_source::fixture("pa42/tests/upstream/rust/cpuid.rs")?;
    let structure = original
        .find("pub struct CpuidResult")
        .ok_or("original result")?;
    let structure_end = structure + original[structure..].find("\n}").ok_or("result end")? + 2;
    let function = original
        .find("pub fn __cpuid_count")
        .ok_or("original query")?;
    let tail = function
        + original[function..]
            .find("    let eax;")
            .ok_or("output declarations")?;
    let tail_end = tail + original[tail..].find("\n}").ok_or("query end")? + 2;
    let sse2 = crate::test_source::fixture("pa42/tests/upstream/rust/sse2.rs")?;
    let store = sse2.find("pub unsafe fn _mm_stream_si32").ok_or("store")?;
    let store_end = store + sse2[store..].find("\n}").ok_or("store end")? + 2;
    let body = crate::test_source::fixture("pa42/tests/spec/source-fixed-registers/provider.rs")?
        .replace("// ORIGINAL_RESULT", &original[structure..structure_end])
        .replace("// ORIGINAL_CPUID_TAIL", &original[tail..tail_end])
        .replace("// ORIGINAL_STREAM_SI32", &sse2[store..store_end]);
    exported_profile(
        &format!("{foundation}{body}"),
        SourcePublication::ModuleBodyOperations,
        "fixed_registers",
    )
}

type FixedForgery = fn(&mut s::Original);
const FIXED_FORGED: [(&str, FixedForgery, &str); 8] = [
    (
        "reserved base",
        |body| {
            columns(body).operands[1].class = s::AssemblyClass::Explicit {
                base: 4,
                bytes: 4,
                xmm: false,
            }
        },
        "source assembly fixed register is reserved or outside the profile",
    ),
    (
        "wrong width",
        |body| {
            columns(body).operands[1].class = s::AssemblyClass::Explicit {
                base: 0,
                bytes: 8,
                xmm: false,
            }
        },
        "assembly fixed register width differs from its integer operand",
    ),
    (
        "same physical register",
        |body| {
            columns(body).operands[2].class = s::AssemblyClass::Explicit {
                base: 0,
                bytes: 4,
                xmm: false,
            }
        },
        "source assembly operands overlap the same explicit register",
    ),
    (
        "unknown view",
        |body| columns(body).pieces[0].modifier = b'h',
        profile::MODIFIER,
    ),
    (
        "changed view disagrees with template",
        |body| columns(body).pieces[0].modifier = b'e',
        MALFORMED,
    ),
    (
        "erased view",
        |body| columns(body).pieces[0].modifier = 0,
        MALFORMED,
    ),
    (
        "explicit placeholder",
        |body| columns(body).pieces[0].operand = 1,
        "source assembly explicit register is named by a placeholder",
    ),
    (
        "wrong bank",
        |body| {
            columns(body).operands[1].class = s::AssemblyClass::Explicit {
                base: 0,
                bytes: 4,
                xmm: true,
            }
        },
        "source assembly fixed register is reserved or outside the profile",
    ),
];

#[test]
fn fixed_registers_keep_their_width_alias_and_view_in_fresh_rows() -> Result {
    let interface = fixed_provider()?;
    let bytes = crates::encode(&interface)?;
    let decoded = crates::decode(&bytes)?;
    assert_eq!(crates::encode(&decoded)?, bytes);
    let (rows, _, _) = raw(&decoded)?;
    let store = original(&rows, "movnti ")?;
    assert!(
        rows.originals[store]
            .assembly
            .as_deref()
            .ok_or("actual store payload")?
            .pieces
            .iter()
            .any(|piece| piece.modifier == b'e')
    );
    let index = original(&rows, "mov {0:r}, rbx")?;
    let actual = rows.originals[index]
        .assembly
        .as_deref()
        .ok_or("actual CPUID payload")?;
    assert_eq!(actual.operands.len(), 4);
    assert_eq!(actual.operands[0].class, s::AssemblyClass::General);
    for (operand, base) in [(1, 0), (2, 1), (3, 2)] {
        assert_eq!(
            actual.operands[operand].class,
            s::AssemblyClass::Explicit {
                base,
                bytes: 4,
                xmm: false
            }
        );
    }
    assert_eq!(
        actual
            .pieces
            .iter()
            .filter(|piece| piece.modifier == b'r')
            .count(),
        2
    );
    for (name, forge, expected) in FIXED_FORGED {
        let mut forged = rows.clone();
        forge(&mut forged.originals[index]);
        let (_, attributes, modules) = raw(&decoded)?;
        let descriptor = decoded.source_descriptor().ok_or("actual descriptor")?;
        let error = g::Payload::from_source_module_body_operations(
            decoded.identity(),
            forged,
            attributes,
            modules,
            descriptor.availability()?.clone(),
            0,
            &mut g::Work::default(),
        )
        .err();
        assert_eq!(error, Some(expected), "{name}");
    }
    Ok(())
}

#[test]
fn tied_scalar_assembly_keeps_separate_input_and_destination_types() -> Result {
    let foundation = crate::test_source::fixture("pa42/tests/spec/asm-native/native.rs")?;
    let (foundation, _) = foundation.split_once("#[repr(simd)]").ok_or("foundation")?;
    let folder = "pa42/tests/spec/source-fixed-registers";
    let aliases = crate::test_source::fixture(&format!("{folder}/alias-operands.rs"))?;
    let payloads = crate::test_source::fixture(&format!("{folder}/scalar-payloads.rs"))?;
    let interface = exported_profile(
        &format!("{foundation}\nuse crate::arch::asm;\n{aliases}\n{payloads}"),
        SourcePublication::ModuleBodyOperations,
        "tied_scalar_assembly",
    )?;
    let bytes = crates::encode(&interface)?;
    let decoded = crates::decode(&bytes)?;
    assert_eq!(crates::encode(&decoded)?, bytes);
    let (rows, _, _) = raw(&decoded)?;
    let pointer = original(&rows, "mov {value:r}, {value:r}")?;
    let float = original(&rows, "not {value:e}")?;
    let [input] = rows.originals[pointer]
        .assembly
        .as_deref()
        .ok_or("pointer operands")?
        .operands
        .as_slice()
    else {
        return Err("expected one tied pointer operand".into());
    };
    let s::AssemblyDestination::Place(s::Place::Local(destination)) = input.output else {
        return Err("expected a local pointer destination".into());
    };
    let input_type = input.ty.ok_or("tied input type")?;
    let float_type = rows.originals[float]
        .assembly
        .as_deref()
        .and_then(|rows| rows.operands.first())
        .and_then(|operand| operand.ty)
        .ok_or("floating register type")?;
    let output = rows.originals[pointer]
        .values
        .iter()
        .position(|value| matches!(value.kind, s::ValueKind::AssemblyOutput { .. }))
        .ok_or("tied output value")?;
    let place_type = rows.originals[pointer].locals[destination as usize].ty;
    assert_eq!(rows.originals[pointer].values[output].ty, place_type);
    assert_ne!(input_type, place_type);
    let mut forged = rows.clone();
    forged.originals[pointer].values[output].ty = input_type;
    assert_eq!(
        v14_error(&decoded, forged)?,
        Some("assembly output differs from its retained typed place")
    );
    let mut forged = rows;
    forged.originals[pointer].values[output].ty = float_type;
    forged.originals[pointer].locals[destination as usize].ty = float_type;
    assert_eq!(v14_error(&decoded, forged)?, Some(profile::TIED_TYPE));
    Ok(())
}

#[test]
fn fixed_mask_registers_keep_their_bank_and_clobber_only_zero() -> Result {
    let foundation = crate::test_source::fixture("pa42/tests/spec/asm-native/native.rs")?;
    let (foundation, _) = foundation.split_once("#[repr(simd)]").ok_or("foundation")?;
    let mask =
        crate::test_source::fixture("pa42/tests/spec/source-wide-registers/mask-operands.rs")?;
    let interface = exported_profile(
        &format!("{foundation}\nuse crate::arch::asm;\n{mask}"),
        SourcePublication::ModuleBodyOperations,
        "fixed_masks",
    )?;
    let bytes = crates::encode(&interface)?;
    let decoded = crates::decode(&bytes)?;
    assert_eq!(crates::encode(&decoded)?, bytes);
    let (rows, _, _) = raw(&decoded)?;
    let fixed = original(&rows, "kmovq k2, k1")?;
    let clobber = original(&rows, "kmovw k0, eax")?;
    let operands = |index: usize| {
        rows.originals[index]
            .assembly
            .as_deref()
            .map(|assembly| assembly.operands.as_slice())
    };
    let fixed_operands = operands(fixed).ok_or("fixed mask operands")?;
    assert_eq!(fixed_operands[0].class, s::AssemblyClass::ExplicitMask(1));
    assert_eq!(fixed_operands[1].class, s::AssemblyClass::ExplicitMask(2));
    let clobbers = operands(clobber).ok_or("clobbered masks")?;
    assert_eq!(clobbers[0].class, s::AssemblyClass::Kreg);
    assert_eq!(clobbers[1].class, s::AssemblyClass::ExplicitMask(0));
    assert!(clobbers[..2].iter().all(s::AssemblyOperand::untyped_output));
    for (number, expected) in [
        (0, "assembly register k0 can only be clobbered"),
        (8, "source assembly fixed mask register is outside its bank"),
    ] {
        let mut forged = rows.clone();
        columns(&mut forged.originals[fixed]).operands[0].class =
            s::AssemblyClass::ExplicitMask(number);
        assert_eq!(v14_error(&decoded, forged)?, Some(expected));
    }
    let mut forged = rows.clone();
    let operand = &mut columns(&mut forged.originals[fixed]).operands[1];
    operand.class = s::AssemblyClass::ExplicitMask(1);
    operand.late = false;
    assert_eq!(
        v14_error(&decoded, forged)?,
        Some("source assembly operands overlap the same explicit register")
    );
    Ok(())
}

fn memory_provider() -> Result<crates::Interface> {
    let foundation = crate::test_source::fixture("pa42/tests/spec/asm-native/native.rs")?;
    let (foundation, _) = foundation.split_once("#[repr(simd)]").ok_or("foundation")?;
    let original = crate::test_source::fixture("pa42/tests/upstream/rust/sse41.rs")?;
    let function = original
        .find("pub unsafe fn _mm_stream_load_si128")
        .ok_or("load")?;
    let start = original[..function]
        .rfind("#[inline]")
        .ok_or("load header")?;
    let end = function + original[function..].find("\n}").ok_or("load end")? + 2;
    let body = crate::test_source::fixture("pa42/tests/spec/source-memory-assembly/provider.rs")?
        .replace("// ORIGINAL_LOAD", &original[start..end]);
    exported_profile(
        &format!("#![feature(auto_traits)]\n{foundation}{body}"),
        SourcePublication::ModuleBodyOperations,
        "memory_assembly",
    )
}

#[test]
fn pure_vector_outputs_require_their_exact_memory_and_result_contract() -> Result {
    let interface = memory_provider()?;
    let bytes = crates::encode(&interface)?;
    let decoded = crates::decode(&bytes)?;
    assert_eq!(crates::encode(&decoded)?, bytes);
    let (rows, _, _) = raw(&decoded)?;
    let index = original(&rows, "movdqa {result}, [{p}]")?;
    let actual = rows.originals[index]
        .assembly
        .as_deref()
        .ok_or("actual vector load")?;
    assert_eq!(actual.operands[0].class, s::AssemblyClass::Vector);
    assert!(actual.operands[0].output.place().is_some());
    assert_eq!(
        actual.instructions[0].options,
        profile::PURE | profile::READONLY | profile::NOSTACK | profile::PRESERVES_FLAGS
    );
    for (forgery, expected) in [
        (
            0,
            "pure assembly requires real outputs and nomem or readonly, without noreturn",
        ),
        (1, "source assembly options are incompatible"),
        (
            2,
            "pure assembly requires real outputs and nomem or readonly, without noreturn",
        ),
    ] {
        let mut forged = rows.clone();
        let assembly = columns(&mut forged.originals[index]);
        match forgery {
            0 => assembly.instructions[0].options &= !profile::READONLY,
            1 => assembly.instructions[0].options |= profile::NOMEM,
            _ => assembly.operands[0].output = s::AssemblyDestination::None,
        }
        let (_, attributes, modules) = raw(&decoded)?;
        let descriptor = decoded.source_descriptor().ok_or("actual descriptor")?;
        let error = g::Payload::from_source_module_body_operations(
            decoded.identity(),
            forged,
            attributes,
            modules,
            descriptor.availability()?.clone(),
            0,
            &mut g::Work::default(),
        )
        .err();
        assert_eq!(error, Some(expected), "forgery {forgery}");
    }
    Ok(())
}

fn wide_provider() -> Result<crates::Interface> {
    let foundation = crate::test_source::fixture("pa42/tests/spec/asm-native/native.rs")?;
    let (foundation, _) = foundation.split_once("#[repr(simd)]").ok_or("foundation")?;
    let mut body =
        crate::test_source::fixture("pa42/tests/spec/source-wide-registers/provider.rs")?;
    let files: [(&str, &[&str]); 3] = [
        (
            "avx.rs",
            &[
                "_mm256_stream_si256",
                "_mm256_stream_pd",
                "_mm256_stream_ps",
            ],
        ),
        ("avx2.rs", &["_mm256_stream_load_si256"]),
        (
            "avx512f.rs",
            &[
                "_mm512_stream_ps",
                "_mm512_stream_pd",
                "_mm512_stream_si512",
                "_mm512_stream_load_si512",
            ],
        ),
    ];
    for (file, names) in files {
        let original = crate::test_source::fixture(&format!("pa42/tests/upstream/rust/{file}"))?;
        for name in names {
            let at = original
                .find(&format!("pub unsafe fn {name}("))
                .ok_or("original function")?;
            let start = original[..at].rfind("#[inline]").ok_or("original header")?;
            let end = at + original[at..].find("\n}").ok_or("original end")? + 2;
            body = body.replace(&format!("// ORIGINAL_{name}"), &original[start..end]);
        }
    }
    exported_profile(
        &format!("#![feature(auto_traits)]\n{foundation}{body}"),
        SourcePublication::ModuleBodyOperations,
        "wide_assembly",
    )
}

#[test]
fn wider_register_classes_round_trip_without_erasing_narrow_payload_types() -> Result {
    let interface = wide_provider()?;
    let bytes = crates::encode(&interface)?;
    let decoded = crates::decode(&bytes)?;
    assert_eq!(crates::encode(&decoded)?, bytes);
    let (rows, _, _) = raw(&decoded)?;
    let mut seen = [0_usize; 4];
    let mut views = [0_usize; 2];
    let mut payloads = [
        std::collections::BTreeSet::new(),
        std::collections::BTreeSet::new(),
    ];
    for body in &rows.originals {
        let Some(assembly) = body.assembly.as_deref() else {
            continue;
        };
        for operand in &assembly.operands {
            let class = match operand.class {
                s::AssemblyClass::Ymm => 0,
                s::AssemblyClass::Zmm => 1,
                _ => continue,
            };
            seen[class] += 1;
            seen[2 + class] += usize::from(operand.output.place().is_some());
            let ty = operand.ty.and_then(|ty| rows.types.get(ty.0 as usize));
            let Some(s::Type::Nominal { declaration, .. }) = ty else {
                return Err("vector payload lost its nominal type".into());
            };
            assert_eq!(declaration.artifact.0, 0);
            let name = rows
                .declarations
                .get(declaration.declaration.0 as usize)
                .and_then(|declaration| declaration.name.as_deref())
                .ok_or("payload name")?;
            payloads[class].insert(name);
        }
        for piece in &assembly.pieces {
            match piece.modifier {
                0 => {}
                b'y' => views[0] += 1,
                b'z' => views[1] += 1,
                _ => return Err("unexpected vector view".into()),
            }
        }
    }
    assert!(seen.into_iter().all(|count| count > 0), "{seen:?}");
    assert_eq!(views, [2, 2]);
    for (class, names) in [
        (0, &["Narrow128", "__m256i"][..]),
        (1, &["Narrow128", "__m256i", "__m512i"][..]),
    ] {
        for name in names {
            assert!(
                payloads[class].contains(name),
                "{name}: {:?}",
                payloads[class]
            );
        }
    }
    Ok(())
}
