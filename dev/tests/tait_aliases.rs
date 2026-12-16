//! Named opaque inference belongs to selected source bodies, not ordinary callers.
use std::{path::Path, process::Command};
type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
const PACKET: &str = "../pa34/tests/spec/named-opaques";

// The ordinary-profile control only declares rejection. The remaining
// rows require a diagnostic about the named rule, including when a
// compiler uses different terminology from the original case table.
fn explains(case: &str, reason: &str, diagnostic: &str) -> bool {
    let alternatives: &[&str] = match case {
        "missing-request" | "host-request-cannot-pay-guest" | "guest-request-cannot-pay-host" => {
            &["type_alias_impl_trait"]
        }
        "unauthorized-body" | "distinct-alias-identities" => &["type mismatch", "mismatched types"],
        "inconsistent-defining-bodies" => &["conflicting hidden", "inconsistent concrete"],
        "bound-violation" => &["trait bound", "trait obligation"],
        "borrow-cannot-be-static" => &["captures a parameter", "borrowed"],
        "nongeneric-defining-argument" => &["distinct generic parameters"],
        "unconstrained-authorization" | "nonopaque-alias" => {
            &["does not define", "unconstrained opaque"]
        }
        "wrong-placement" => &["requires a function"],
        "word-payload" | "nonpath-payload" => &["list of type alias"],
        "unknown-path" => &["unresolved", "cannot find"],
        "foreign-alias-owner" => &["local type alias", "foreign alias"],
        _ => &[],
    };
    reason == "-"
        || reason
            .split('|')
            .chain(alternatives.iter().copied())
            .any(|term| diagnostic.contains(term))
}

#[test]
fn defining_aliases_keep_identity_captures_and_crate_authority() -> Result {
    let packet = Path::new(env!("CARGO_MANIFEST_DIR")).join(PACKET);
    let table = std::fs::read_to_string(packet.join("cases.tsv"))?;
    let mut failures = Vec::new();
    let mut count = 0;
    for row in table.lines() {
        let columns: Vec<_> = row.split('\t').collect();
        let [name, host, expected, profile, guests, reason] = columns.as_slice() else {
            return Err("invalid named opaque declaration".into());
        };
        let mut command = Command::new(crate::compiler::path());
        command.args([
            if *guests == "-" {
                "--emit-types"
            } else {
                "--emit-lowir"
            },
            "--cap-lints=allow",
            "--edition=2024",
        ]);
        if *profile != "ordinary" {
            command
                .args([
                    "--crate-name",
                    "core",
                    "--crate-disambiguator",
                    "named_aliases",
                ])
                .args(["--source-core", "core@named_aliases"]);
        }
        if *guests != "-" {
            let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../obj/named-aliases")
                .join(format!("{name}-{}", std::process::id()));
            std::fs::create_dir_all(&folder)?;
            for entry in guests.split('|') {
                let (identity, file) = entry.split_once('=').ok_or("invalid named alias guest")?;
                command
                    .arg("--source-guest")
                    .arg(format!("{identity}={}", packet.join(file).display()));
            }
            let main = folder.join("main.rs");
            std::fs::write(&main, "#![feature(no_core)]\n#![no_core]\nfn main(){}")?;
            command
                .arg("--source-guest")
                .arg(format!("launch@2024={}", main.display()));
        }
        let output = command.arg(packet.join(host)).output()?;
        let diagnostic = String::from_utf8_lossy(&output.stderr);
        let status = Some(expected.parse::<i32>()?);
        let infrastructure = [
            "budget exceeded",
            "exceed their work",
            "panicked at",
            "internal compiler error",
            "requires `future_trait`",
            "--source-guest requires",
            "invalid inference identity",
            "unsupported active source-core feature or undefined library feature request",
        ];
        if output.status.code() != status
            || infrastructure.iter().any(|word| diagnostic.contains(word))
        {
            failures.push(format!(
                "{name}: {:?}, expected{status:?}: {diagnostic}",
                output.status.code()
            ));
        }
        // The packet declares the rejected construct. Compilers may word
        // the diagnostic differently, but a partial view or unsupported
        // operation cannot establish the expected language rejection.
        if *expected == "1"
            && (!output.stdout.is_empty()
                || !diagnostic.contains("ERROR:")
                || diagnostic.contains("not implemented")
                || diagnostic.contains("unsupported expression")
                || !explains(name, reason, &diagnostic))
        {
            failures.push(format!("{name}: expected {reason}, got {diagnostic}"));
        }
        count += 1;
    }
    assert_eq!(count, 27);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    Ok(())
}
