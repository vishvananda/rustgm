//! Checked ymm operands keep their source rules through native lowering.
//! The legacy export profile retains its separate boundary.
use super::Result;
use crate::pipeline;
use std::fmt::Write as _;
const PACKET: &str = "pa42/tests/spec/asm-ymm";
/// rustc's typing rejections, each with this checker's reason.
const REJECTED: [(&str, &str); 6] = [
    ("scalar-u8", "incompatible with register class"),
    ("no-avx", "requires the avx target feature"),
    ("wide", "128 or 256 bits"),
    ("short", "128 or 256 bits"),
    ("modifier-e", "not supported by its class"),
    ("xmm-256", "exactly 128 bits"),
];
/// Accepted forms all lower through the native profile.
const ACCEPTED: [&str; 10] = [
    "stream-ps",
    "stream-pd",
    "stream-si256",
    "vector-i32x4",
    "vector-i16x16",
    "scalar-f64",
    "scalar-u32",
    "avx2-implies",
    "modifier-x",
    "output",
];
const YMM: &str = crate::support::initial_assembly::YMM;

/// A core stream store after `prefix`: its crate attribute and `arch`
/// re-export are dropped, its call names `asm` as `call` does, and its
/// derived vector Clone/Copy becomes explicit.
fn stream_source(path: &str, mut text: String, call: &str) -> Result<String> {
    let input = crate::test_source::fixture(path)?;
    let vector = input
        .lines()
        .find_map(|line| line.strip_prefix("pub struct "))
        .and_then(|rest| rest.split('(').next())
        .ok_or("stream vector declaration")?;
    for line in input
        .lines()
        .filter(|line| !line.starts_with("#!") && !line.starts_with("mod arch "))
    {
        text.push_str(
            &line
                .replace("#[derive(Clone, Copy)]", "")
                .replace("crate::arch::asm!", call),
        );
        text.push('\n');
    }
    write!(
        text,
        "impl Clone for {vector}{{fn clone(&self)->Self{{*self}}}}impl Copy for {vector}{{}}"
    )?;
    Ok(text)
}

/// `_mm256_stream_ps` on the publishable native prelude, whose source-owned
/// `arch` module declares `asm`.
fn export_source() -> Result<String> {
    let mut prefix = super::lowering::native_prefix("#[repr(simd)]")?;
    prefix.push_str("impl<T:Copy,const N:usize>Clone for [T;N]{fn clone(&self)->Self{*self}}impl<T:Copy,const N:usize>Copy for [T;N]{}");
    stream_source(
        &format!("{PACKET}/stream-ps.rs"),
        prefix,
        "crate::arch::asm!",
    )
}

fn case_source(name: &str) -> Result<String> {
    let path = format!("{PACKET}/{name}.rs");
    if name.starts_with("stream-") {
        let mut prefix = super::vectors::foundation()?;
        prefix.push_str("#[rustc_builtin_macro(concat)]macro_rules!concat{($($t:tt)*)=>{};}");
        stream_source(&path, prefix, "asm!")
    } else {
        super::vectors::fixture_source(&path)
    }
}

/// The function holding a case's asm: core's stream store or `f`.
fn entry(name: &str) -> String {
    name.strip_prefix("stream-")
        .map_or_else(|| "f".to_owned(), |store| format!("_mm256_stream_{store}"))
}

/// Typing alone, then native lowering of `entry` as the only export, which
/// applies the initial assembly profile.
pub(super) fn check(text: &str, entry: &str) -> Result<(Result, Result)> {
    let report = crate::test_source::source_provider(text, "ymm_asm")?;
    let mut analysis = match pipeline::analyze_source(&report) {
        Ok(analysis) => analysis,
        Err(error) => return Ok((Err(error.to_string().into()), Ok(()))),
    };
    let export = super::lowering::root(&report, &analysis.facts, entry)?;
    let lowered = crate::lower::instances::build_roots_prepared(
        &report,
        &mut analysis.facts,
        crate::lower::Roots {
            entry: None,
            exports: &[export],
        },
        analysis.prepared,
    )
    .map(drop)
    .map_err(|error| error.to_string().into());
    Ok((Ok(()), lowered))
}

#[test]
fn ymm_operands_type_like_rustc_and_lower_natively() -> Result {
    let mut failures = Vec::new();
    for (name, reason) in REJECTED {
        match check(&case_source(name)?, &entry(name))? {
            (Err(error), _) if error.to_string().contains(reason) => {}
            (typed, _) => failures.push(format!("{name}: typing {typed:?}")),
        }
    }
    for name in ACCEPTED {
        let outcome = check(&case_source(name)?, &entry(name))?;
        if !matches!(outcome, (Ok(()), Ok(()))) {
            failures.push(format!("{name}: {outcome:?}"));
        }
    }
    // The legacy module-body profile rejects YMM operands at export.
    match crate::module_packets::exported_profile(
        &export_source()?,
        crate::lower::instances::SourcePublication::ModuleBodies,
        "ymm_export",
    ) {
        Err(error) if error.to_string().contains(YMM) => {}
        outcome => failures.push(format!("stream-ps export: {:?}", outcome.err())),
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}
