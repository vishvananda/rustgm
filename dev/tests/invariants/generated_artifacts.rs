//! Generated callables have separate public and original signature results.
use crate::{
    lower::instances::SourcePublication,
    module_packets as test,
    support::crates::{
        self,
        generics::{self as g, source as s},
        owner_catalog::BodyKind,
    },
};
use test::Result;

#[test]
fn generated_async_packet_preserves_the_public_future_and_authored_output() -> Result {
    let provider = seed()?;
    let (raw, attributes, modules) = test::raw(&provider)?;
    let index = raw
        .functions
        .iter()
        .position(|row| {
            raw.declarations[row.declaration.0 as usize].name.as_deref() == Some("ready")
        })
        .ok_or("actual authored async callable")?;
    let availability = provider
        .source_descriptor()
        .ok_or("signature seed descriptor")?
        .availability()?
        .clone();
    let seal = |rows| {
        g::Payload::from_source_module_generated_bodies(
            provider.identity(),
            rows,
            attributes.clone(),
            modules.clone(),
            availability.clone(),
            0,
            &mut g::Work::default(),
        )
    };
    let mut bytes = crates::encode(&provider)?;
    assert_eq!(bytes[13..15], 16_u16.to_le_bytes());
    let decoded = crates::decode(&bytes)?;
    assert_eq!(crates::encode(&decoded)?, bytes);
    let rows = decoded
        .source_descriptor()
        .ok_or("decoded generated descriptor")?
        .rows();
    assert_eq!(rows.functions[index], raw.functions[index]);
    assert_ne!(
        rows.functions[index].original.result,
        rows.functions[index].callable.result
    );
    assert_eq!(rows.body_owners(), raw.body_owners);
    assert_eq!(rows.originals, raw.originals);

    bytes[13..15].copy_from_slice(&14_u16.to_le_bytes());
    assert_eq!(
        crates::decode(&bytes).err(),
        Some("unknown source body owner kind")
    );
    let s::FunctionBody::GeneratedAsync(body) = raw.functions[index].body else {
        return Err("generated witness lost its authored body".into());
    };
    let s::Type::OpaqueFuture(future) = raw.types[raw.functions[index].callable.result.0 as usize]
    else {
        return Err("generated callable lost its actual opaque result".into());
    };
    let original = rows.original(body)?;
    assert_eq!(original.declaration, rows.functions[index].declaration);
    assert_eq!(
        rows.types[original.result.0 as usize],
        rows.types[rows.opaque_futures[future.0 as usize].output.0 as usize]
    );
    let mut changed = raw.clone();
    changed.body_owners[body.0 as usize].kind = BodyKind::Function;
    assert_eq!(
        seal(changed).err(),
        Some("source original has duplicate, foreign or incompatible ownership")
    );
    let mut changed = raw.clone();
    changed.functions[index].callable.result = changed.functions[index].original.result;
    assert!(seal(changed).is_err());
    let mut changed = raw;
    let unit = changed
        .types
        .iter()
        .position(|row| *row == s::Type::Scalar(crates::Scalar::Unit))
        .ok_or("signature seed unit type")?;
    let bad_output = g::TypeRef(u32::try_from(unit)?);
    changed.opaque_futures[future.0 as usize].output = bad_output;
    assert!(seal(changed).is_err());
    Ok(())
}

#[test]
fn fresh_client_reconstructs_the_real_deferred_async_body() -> Result {
    use crate::body::{
        ir::Owner,
        promote::Scratch,
        transported_originals::{SourceTarget, demand_source_target},
    };

    let packet = crates::decode(&crates::encode(&seed()?)?)?;
    let (report, analysis, _) = crate::source_packets::client_analysis(
        packet,
        concat!(
            "#![feature(no_core)]#![no_core]extern crate base;",
            "pub fn accepts(value: u32) { let _ = base::ready(value); }",
        ),
    )?;
    let mut facts = analysis.facts;
    let definition = find_definition(&report, "ready", true)?;
    let family = facts
        .authored_async_family(definition)?
        .ok_or("actual imported async shape")?;
    assert!(family.origin.source().is_none());
    assert!(facts.checked_future_origin(family.future).is_err());
    facts.open_lowering_account(&report)?;
    let original = demand_source_target(
        &report,
        &mut facts,
        SourceTarget::Declaration(definition),
        &mut Scratch::default(),
    )?;
    let body = &original.template().body;
    assert!(
        matches!(body.owner, Owner::AsyncBody { identity, future, signature }
        if identity == family.identity && future == family.future && signature == family.signature)
    );
    assert_eq!(body.result, family.output);
    assert_eq!(body.source, family.origin);
    let inputs =
        crate::pipeline::OriginalInput::prepare_imported(&mut facts, body, original.contract())?;
    assert_eq!(inputs.key, body.key());
    assert_eq!(inputs.source, body.source);
    assert!(facts.checked_future_origin(family.future).is_err());
    Ok(())
}

#[test]
fn fresh_client_proves_one_original_and_lowers_two_future_constructors() -> Result {
    let packet = crates::decode(&crates::encode(&seed()?)?)?;
    let (report, analysis, _) = crate::source_packets::client_analysis(
        packet,
        concat!(
            "#![feature(no_core)]#![no_core]extern crate base;",
            "pub fn constructs(word: u32, byte: u8) {",
            "let _first = base::ready(word); let _second = base::ready(byte); }",
        ),
    )?;
    let mut facts = analysis.facts;
    let definition = find_definition(&report, "ready", true)?;
    let family = facts
        .authored_async_family(definition)?
        .ok_or("actual imported async shape")?;
    let symbol = facts
        .crates
        .as_deref()
        .and_then(|linkage| linkage.rust_symbol(definition))
        .ok_or("actual imported async linkage")?;
    let prefix = format!("{symbol}.i");
    let program = crate::lower::instances::build_roots_prepared(
        &report,
        &mut facts,
        crate::lower::Roots {
            entry: None,
            exports: &[find_definition(&report, "constructs", false)?],
        },
        analysis.prepared,
    )?;
    assert_eq!(facts.checked_future_origin(family.future)?.0, definition);
    let constructors = program
        .symbols
        .iter()
        .filter(|symbol| symbol.name.starts_with(&prefix) && symbol.body.is_some());
    assert_eq!(constructors.count(), 2);
    Ok(())
}

#[test]
fn fresh_client_lowers_required_poll_from_imported_roles_and_body() -> Result {
    let packet = crates::decode(&crates::encode(&seed()?)?)?;
    let (report, analysis, _) = crate::source_packets::client_analysis(
        packet,
        r"#![feature(no_core)]
        #![no_core]
        extern crate base;

        pub fn poll_ready(value: u32) -> u32 {
            let marker = ();
            let mut context = base::Context { _marker: &marker };
            let mut future = base::ready(value);
            let pinned = base::Pin { pointer: &mut future };
            match base::Future::poll(pinned, &mut context) {
                base::Poll::Ready(value) => value,
                base::Poll::Pending => 0,
            }
        }",
    )?;
    let mut facts = analysis.facts;
    let poll = find_definition(&report, "poll", true)?;
    let symbol = facts
        .crates
        .as_deref()
        .and_then(|linkage| linkage.rust_symbol(poll))
        .ok_or("actual imported poll linkage")?;
    let prefix = format!("{symbol}.i");
    let program = crate::lower::instances::build_roots_prepared(
        &report,
        &mut facts,
        crate::lower::Roots {
            entry: None,
            exports: &[find_definition(&report, "poll_ready", false)?],
        },
        analysis.prepared,
    )?;
    assert!(
        program
            .symbols
            .iter()
            .any(|symbol| symbol.name.starts_with(&prefix) && symbol.body.is_some())
    );
    Ok(())
}

fn find_definition(
    report: &crate::resolve::expansion::Report,
    name: &str,
    imported: bool,
) -> Result<crate::resolve::model::DefId> {
    let index = report
        .resolution
        .definitions
        .iter()
        .position(|row| {
            row.node.is_none() == imported && report.package.names.get(row.name) == name
        })
        .ok_or("actual function declaration")?;
    Ok(crate::resolve::model::DefId(u32::try_from(index)?))
}

fn seed() -> Result<crates::Interface> {
    seed_from("ready.rs")
}

#[test]
fn generated_async_packet_rejects_await_with_a_different_poll_evaluation() -> Result {
    let provider = seed_from("suspended.rs")?;
    let (mut raw, attributes, modules) = test::raw(&provider)?;
    let await_value = raw
        .originals
        .iter_mut()
        .flat_map(|original| &mut original.values)
        .find(|value| matches!(value.kind, s::ValueKind::Await { .. }))
        .ok_or("actual await in generated original")?;
    let s::ValueKind::Await {
        future, signature, ..
    } = await_value.kind
    else {
        return Err("await changed operation".into());
    };
    await_value.kind = s::ValueKind::Await {
        future,
        poll: future,
        signature,
    };
    let availability = provider
        .source_descriptor()
        .ok_or("generated descriptor")?
        .availability()?;
    let result = g::Payload::from_source_module_generated_bodies(
        provider.identity(),
        raw,
        attributes,
        modules,
        availability.clone(),
        0,
        &mut g::Work::default(),
    );
    assert_eq!(
        result.err(),
        Some("source await lost the immediately preceding poll evaluation in its block")
    );
    Ok(())
}

#[test]
fn generated_async_packet_rejects_a_yield_in_the_async_original() -> Result {
    let provider = seed_from("suspended.rs")?;
    let (mut raw, attributes, modules) = test::raw(&provider)?;
    let await_value = raw
        .originals
        .iter_mut()
        .flat_map(|original| &mut original.values)
        .find(|value| matches!(value.kind, s::ValueKind::Await { .. }))
        .ok_or("actual await in generated original")?;
    let s::ValueKind::Await { future, .. } = await_value.kind else {
        return Err("await changed operation".into());
    };
    await_value.kind = s::ValueKind::Yield { item: future };
    let availability = provider
        .source_descriptor()
        .ok_or("generated descriptor")?
        .availability()?;
    let result = g::Payload::from_source_module_generated_bodies(
        provider.identity(),
        raw,
        attributes,
        modules,
        availability.clone(),
        0,
        &mut g::Work::default(),
    );
    assert_eq!(
        result.err(),
        Some("source yield requires its actual generated original")
    );
    Ok(())
}

#[test]
fn fresh_client_rebuilds_suspension_for_polling_an_imported_async_body() -> Result {
    let packet = crates::decode(&crates::encode(&seed_from("suspended.rs")?)?)?;
    let descriptor = packet
        .source_descriptor()
        .ok_or("generated suspension descriptor")?;
    let rows = descriptor.rows();
    assert!(rows.originals.iter().flat_map(|original| &original.values).any(|value|
        matches!(value.kind, s::ValueKind::Await { future, poll, .. } if future != poll)));
    let outer = rows
        .functions
        .iter()
        .find(|header| {
            rows.declarations[header.declaration.0 as usize]
                .name
                .as_deref()
                == Some("suspends_in_block")
        })
        .ok_or("actual enclosing async function")?;
    let blocks = rows
        .functions
        .iter()
        .filter_map(|header| {
            let declaration = &rows.declarations[header.declaration.0 as usize];
            if declaration.public || declaration.definition.parent != Some(outer.declaration) {
                return None;
            }
            if let s::FunctionBody::GeneratedAsync(body) = header.body {
                Some(body)
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    let [first, second] = blocks.as_slice() else {
        return Err("the two async blocks lost their private original owners".into());
    };
    assert_ne!(first, second);
    let source = crate::test_source::fixture(
        "pa43/tests/spec/source-generated-transport/suspended-client.rs",
    )?;
    let (report, analysis, _) = crate::source_packets::client_analysis(packet, &source)?;
    let mut facts = analysis.facts;
    let definition = find_definition(&report, "suspends", true)?;
    let family = facts
        .authored_async_family(definition)?
        .ok_or("imported async shape")?;
    crate::lower::instances::build_roots_prepared(
        &report,
        &mut facts,
        crate::lower::Roots {
            entry: None,
            exports: &[
                find_definition(&report, "resume", false)?,
                find_definition(&report, "resume_block", false)?,
            ],
        },
        analysis.prepared,
    )?;
    assert!(facts.types.has_suspension_frame(family.future));
    Ok(())
}

fn seed_from(file: &str) -> Result<crates::Interface> {
    let foundation =
        crate::test_source::fixture("pa31/tests/spec/source-enum-role-transport/provider.rs")?;
    let foundation = foundation
        .split_once("#[lang=\"tuple_trait\"]")
        .ok_or("actual role foundation")?
        .0;
    let roles =
        crate::test_source::fixture("pa31/tests/spec/source-async-drop-transport/provider.rs")?;
    let roles = roles
        .split_once("#[lang = \"async_drop\"]")
        .ok_or("actual future role group")?
        .0;
    let authored = crate::test_source::fixture(&format!(
        "pa43/tests/spec/source-generated-transport/{file}"
    ))?;
    let source = format!("#![feature(auto_traits,fundamental)]\n{foundation}{roles}\n{authored}");
    test::exported_profile(
        &source,
        SourcePublication::ModuleGeneratedBodies,
        "generated_abi_rows",
    )
}
