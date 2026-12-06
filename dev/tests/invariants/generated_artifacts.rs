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

fn seed() -> Result<crates::Interface> {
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
    let ready = crate::test_source::fixture("pa43/tests/spec/source-generated-transport/ready.rs")?;
    let source = format!("#![feature(auto_traits,fundamental)]\n{foundation}{roles}\n{ready}");
    test::exported_profile(
        &source,
        SourcePublication::ModuleGeneratedBodies,
        "generated_abi_rows",
    )
}
