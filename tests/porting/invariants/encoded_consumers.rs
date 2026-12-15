//! Complete encoded source families drive real fresh named executable proof.
use crate::{
    expand::config::Config,
    lower::instances::SourcePublication,
    module_packets::{self, Result},
    resolve::{
        bindings::Context,
        load::{InputFile, Sources},
    },
    support::{
        bindings::Mode,
        crates::{self, CrateIdentity, Dependencies, Dependency},
        source::SourceFile,
    },
};
use std::{path::Path, sync::Arc};
#[path = "decoded_contracts.rs"]
mod contracts;
#[path = "written_policies.rs"]
mod modifiers;

const HOLDER: &str = "\npub trait Holder<V>{fn carry<U>(value:U)->U{value}fn borrow(value:&V)->&V{value}}impl Holder<u8> for u8{}";
const CALLER: &str = r#"#![feature(no_core)]
#![no_core]
unsafe extern "C" {fn observe(value:u8);}
#[unsafe(no_mangle)]
pub extern "C" fn provided_observed()->u8 {
    let value=<u8 as base::Holder<u8>>::carry::<u8>(7u8);
    let borrowed=<u8 as base::Holder<u8>>::borrow(&value);
    *borrowed
}
fn main(){unsafe{observe(provided_observed());}}
"#;
struct NoFiles;
impl Sources for NoFiles {
    fn read(&mut self, _: &Path) -> std::result::Result<Option<InputFile>, String> {
        Ok(None)
    }
}
fn provider(extra: &str) -> Result<(String, crates::Interface)> {
    let mut source = crate::test_source::fixture(
        "pa31/tests/spec/source-header-transport/semantic-provider-qualified.rs",
    )?;
    source.push_str(HOLDER);
    source.push_str(extra);
    let artifact = module_packets::exported_profile(
        &source,
        SourcePublication::ProvidedContracts,
        "provided_contracts",
    )?;
    Ok((source, artifact))
}
fn context(artifact: crates::Interface) -> Result<Context> {
    let provider = artifact.identity().clone();
    Ok(Context {
        artifacts: crate::support::crates::ArtifactContext::Inspection,
        crate_name: Some("encoded_consumer".into()),
        current: Some(CrateIdentity::new(
            "encoded_consumer",
            "provided_contracts",
        )?),
        dependencies: Some(Arc::new(Dependencies::new(
            vec![artifact],
            vec![Dependency::new("base".into(), provider.clone())?],
        )?)),
        mode: Mode::SourceClient { provider },
    })
}
fn client<R>(
    artifact: crates::Interface,
    source: &str,
    inspect: impl FnOnce(
        &crate::resolve::expansion::Report,
        &crate::sema::model::Declarations,
        &crate::lowir::program::Program,
    ) -> R,
) -> Result<R> {
    let context = context(artifact)?;
    Ok(crate::lower::instances::with_provided_client(
        crate::resolve::crates::ConsumerRequest::new(
            InputFile {
                identity: "encoded-consumer.rs".into(),
                path: "encoded-consumer.rs".into(),
                source: SourceFile::new(source.as_bytes().to_vec())?,
            },
            &mut NoFiles,
            &Config::default(),
            &context,
        ),
        inspect,
    )?)
}
#[test]
fn encoded_full_family_reloads_named_carry_borrow_and_fresh_instances() -> Result {
    let (source, artifact) = provider("")?;
    let bytes = crates::encode(&artifact)?;
    assert_eq!(bytes.get(12..15), Some([11, 1, 0].as_slice()));
    let decoded = crates::decode(&bytes)?;
    assert_eq!(decoded, artifact);
    assert_eq!(crates::encode(&decoded)?, bytes);
    let descriptor = decoded.source_descriptor().ok_or("decoded descriptor")?;
    let rows = descriptor.rows();
    assert!(rows.functions.iter().any(|row| {
        rows.declarations[row.declaration.0 as usize]
            .name
            .as_deref()
            == Some("clone_from")
    }));
    let lowir = client(
        decoded,
        CALLER,
        |report, facts, program| -> Result<Vec<u8>> {
            assert_eq!(
                report.package.units.len(),
                1,
                "provider source was parsed in consumer"
            );
            let imported = report.resolution.crates.as_deref().ok_or("fresh catalog")?;
            let linkage = facts.crates.as_deref().ok_or("fresh linkage")?;
            let catalog = linkage.origin_catalog().ok_or("actual catalog")?;
            let mut instances = 0;
            for definition in imported.generic_definitions() {
                let definition = definition?;
                let actual = &report.resolution.definitions[definition.0 as usize];
                assert!(actual.node.is_none());
                let name = report.package.names.get(actual.name);
                if name == "clone_from" {
                    assert!(
                        !matches!(facts.function_header(definition), Ok(Some(_))),
                        "unrequested default body was eagerly proved"
                    );
                }
                if name == "clone" {
                    let policy = facts.must_use_contract(report, definition)?;
                    // The concrete override has no marker; the actual trait method does.
                    if let Some(policy) = policy {
                        assert_eq!(
                            policy.reason,
                            Some(
                                "cloning is often expensive and is not expected to have side effects"
                            )
                        );
                        assert!(policy.origin.imported().is_some());
                    }
                }
                if !matches!(name, "carry" | "borrow") {
                    continue;
                }
                let header = facts
                    .function_header(definition)?
                    .ok_or("demanded actual body header")?;
                assert_eq!(
                    header.declaration,
                    crate::resolve::body_origin::DeclarationOrigin::Imported(
                        catalog.declaration(definition)?
                    )
                );
                assert!(header.environment.is_some());
                let symbol = linkage
                    .rust_symbol(definition)
                    .ok_or("actual method symbol")?;
                let prefix = format!("{symbol}.i");
                assert_eq!(
                    program
                        .symbols
                        .iter()
                        .filter(|symbol| symbol.body.is_some() && symbol.name.starts_with(&prefix))
                        .count(),
                    1,
                    "{name}"
                );
                instances += 1;
            }
            assert_eq!(instances, 2);
            let mut lowir = Vec::new();
            crate::lowir::writer::write(program, &mut lowir)?;
            Ok(lowir)
        },
    )??;
    let output = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../obj/parallel/all-attribute-selected-output-v1/provided-contracts-native");
    std::fs::create_dir_all(&output)?;
    std::fs::write(
        output.join(".keep-artifacts"),
        "Encoded full-family native7 inputs\n",
    )?;
    std::fs::write(output.join("provider.rs"), source)?;
    std::fs::write(output.join("caller.rs"), CALLER)?;
    std::fs::write(output.join("provider.rgcrate"), bytes)?;
    std::fs::write(output.join("consumer.lowir"), lowir)?;
    Ok(())
}

#[test]
fn encoded_calls_reject_real_wrong_type_arity_trait_and_dead_borrow() -> Result {
    let (_, artifact) = provider("")?;
    let bytes = crates::encode(&artifact)?;
    for source in [
        "fn main(){let _=<u8 as base::Holder<u8>>::carry::<u8>(true);}",
        "fn main(){let _=<u8 as base::Holder<u8>>::carry::<u8>();}",
        "fn main(){let _=<u8 as base::Holder<bool>>::carry::<u8>(7u8);}",
        "fn main(){let borrowed;{let value=7u8;borrowed=<u8 as base::Holder<u8>>::borrow(&value);}let _=*borrowed;}",
    ] {
        let source = format!("#![feature(no_core)]#![no_core]{source}");
        let Err(error) = client(crates::decode(&bytes)?, &source, |_, _, _| ()) else {
            return Err("malformed named call accepted".into());
        };
        let message = error.to_string();
        for setup in [
            "header budget",
            "missing value type",
            "no such method",
            "pending",
            "not implemented",
            "unsupported",
        ] {
            assert!(
                !message.contains(setup),
                "wrong call failed at setup instead of its argument/region obligation: {message}"
            );
        }
        eprintln!("actual encoded call rejection: {error}");
    }
    Ok(())
}

#[test]
fn wider_register_body_uses_its_owner_features_even_for_a_stronger_caller() -> Result {
    use crate::support::crates::generics::source as s;
    let foundation = crate::test_source::fixture("pa42/tests/spec/asm-native/native.rs")?;
    let (foundation, _) = foundation.split_once("#[repr(simd)]").ok_or("foundation")?;
    // These authored companions do not call the original streaming functions:
    // their unsubstituted original markers are comments in this isolated test.
    let body = crate::test_source::fixture("pa42/tests/spec/source-wide-registers/provider.rs")?;
    let artifact = module_packets::exported_profile(
        &format!("#![feature(auto_traits)]\n{foundation}{body}"),
        SourcePublication::ModuleBodyOperations,
        "wide_owner",
    )?;
    let source =
        crate::test_source::fixture("pa42/tests/spec/source-wide-registers/forged_client.rs")?;
    let program =
        crate::source_packets::client(crates::decode(&crates::encode(&artifact)?)?, &source)?;
    assert!(program.assembly_templates().is_some());
    let (mut rows, attributes, modules) = module_packets::raw(&artifact)?;
    let declarations = &rows.declarations;
    let body = rows
        .originals
        .iter_mut()
        .find(|body| {
            declarations[body.declaration.0 as usize].name.as_deref() == Some("narrow128_ymm")
        })
        .ok_or("narrow original")?;
    let assembly = body.assembly.as_deref_mut().ok_or("actual assembly")?;
    assert!(
        assembly
            .operands
            .iter()
            .all(|operand| operand.class == s::AssemblyClass::Ymm)
    );
    for operand in &mut assembly.operands {
        operand.class = s::AssemblyClass::Zmm;
    }
    let decoded = rewrite_assembly_source(&artifact, (rows, attributes, modules))?;
    let error = crate::source_packets::client(decoded, &source)
        .err()
        .ok_or("forged body was admitted")?;
    assert!(
        error
            .to_string()
            .contains("assembly register class requires the avx512f target feature"),
        "{error}"
    );
    Ok(())
}

#[test]
fn fixed_wide_mask_requires_its_owners_avx512bw() -> Result {
    let foundation = crate::test_source::fixture("pa42/tests/spec/asm-native/native.rs")?;
    let (foundation, _) = foundation.split_once("#[repr(simd)]").ok_or("foundation")?;
    let mask =
        crate::test_source::fixture("pa42/tests/spec/source-wide-registers/mask-operands.rs")?;
    let artifact = module_packets::exported_profile(
        &format!("{foundation}\nuse crate::arch::asm;\n{mask}"),
        SourcePublication::ModuleBodyOperations,
        "wide_mask_owner",
    )?;
    let source = r#"#![feature(no_core, asm_native_fixture)]
#![no_core]
extern crate base;
#[target_feature(enable = "avx512bw")]
unsafe fn stronger(value: u64) -> u64 { unsafe { base::fixed_mask::<u8>(value) } }
#[unsafe(no_mangle)]
pub unsafe extern "C" fn probe(value: u64) -> u64 { unsafe { stronger(value) } }
"#;
    let honest =
        crate::source_packets::client(crates::decode(&crates::encode(&artifact)?)?, source)?;
    assert!(honest.assembly_templates().is_some());
    let (rows, mut attributes, modules) = module_packets::raw(&artifact)?;
    let features = attributes
        .functions
        .iter_mut()
        .find(|row| {
            rows.declarations[row.declaration.0 as usize]
                .name
                .as_deref()
                == Some("fixed_mask")
        })
        .and_then(|row| row.callable.as_deref_mut())
        .and_then(|row| row.target_features.as_mut())
        .ok_or("actual defining mask features")?;
    features.names = Box::new(["avx512f".into()]);
    let forged = rewrite_assembly_source(&artifact, (rows, attributes, modules))?;
    let error = crate::source_packets::client(forged, source)
        .err()
        .ok_or("forged mask was admitted")?;
    assert!(
        error
            .to_string()
            .contains("32 or 64 bits requires the avx512bw target feature"),
        "{error}"
    );
    Ok(())
}

fn rewrite_assembly_source(
    artifact: &crates::Interface,
    (rows, attributes, modules): module_packets::Raw,
) -> Result<crates::Interface> {
    use crate::support::crates::generics as g;
    let descriptor = artifact.source_descriptor().ok_or("source descriptor")?;
    let payload = g::Payload::from_source_module_body_operations(
        artifact.identity(),
        rows,
        attributes,
        modules,
        descriptor.availability()?.clone(),
        0,
        &mut g::Work::default(),
    )?;
    let mut forged = crates::Interface::new(
        artifact.identity().clone(),
        artifact.dependencies().to_vec(),
        Vec::new(),
    )?
    .with_generic_payload(payload)?
    .with_loader_flags(artifact.loader_flags())?;
    if let Some(macros) = artifact.macros() {
        forged = forged.with_macros(macros.clone())?;
    }
    Ok(crates::decode(&crates::encode(&forged)?)?)
}
