//! Generated callables have separate public and original signature results.
use crate::{
    lower::instances::SourcePublication,
    module_packets as test,
    support::{
        bindings::LangItem,
        crates::{
            self,
            generics::{self as g, source as s},
            owner_catalog::BodyKind,
        },
    },
};
use test::Result;

#[test]
fn generated_async_packet_preserves_the_public_future_and_authored_output() -> Result {
    let provider = seed()?;
    let (mut raw, attributes, modules) = test::raw(&provider)?;
    let index = generated(&mut raw)?;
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
    let payload = seal(raw.clone())?;
    let interface = crates::Interface::new(provider.identity().clone(), Vec::new(), Vec::new())?
        .with_generic_payload(payload)?;
    let mut bytes = crates::encode(&interface)?;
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
    let Some(recipe) = changed.opaque_futures.last_mut() else {
        return Err("generated witness lost its future recipe".into());
    };
    recipe.output = bad_output;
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
    let source = format!(
        "#![feature(auto_traits,fundamental)]\n{foundation}{roles}\npub fn ready<T: Copy>(value:T)->T {{value}}\n"
    );
    test::exported_profile(
        &source,
        SourcePublication::ModuleBodyOperations,
        "generated_abi_rows",
    )
}

fn generated(rows: &mut s::SourceRows) -> Result<usize> {
    let index = rows
        .functions
        .iter()
        .position(|row| {
            rows.declarations[row.declaration.0 as usize]
                .name
                .as_deref()
                == Some("ready")
        })
        .ok_or("actual signature seed")?;
    let header = &mut rows.functions[index];
    let s::FunctionBody::Original(body) = header.body else {
        return Err("signature seed lost its ordinary original".into());
    };
    let role = |kind| {
        rows.roles
            .iter()
            .find(|role| role.role == kind)
            .map(|role| role.declaration)
            .ok_or("original compiler role is missing")
    };
    let first = u32::try_from(rows.arguments.len())?;
    let output = header.original.result;
    rows.arguments.push(s::Argument::Type(output));
    let reference = s::OpaqueFutureRef(u32::try_from(rows.opaque_futures.len())?);
    rows.opaque_futures.push(s::OpaqueFuture {
        declaration: header.declaration,
        ordinal: 0,
        captures: g::Range {
            start: first,
            end: first + 1,
        },
        output,
        future_trait: role(LangItem::Future)?,
        output_member: role(LangItem::FutureOutput)?,
        trait_result: false,
    });
    header.callable.result = g::TypeRef(u32::try_from(rows.types.len())?);
    rows.types.push(s::Type::OpaqueFuture(reference));
    rows.body_owners[body.0 as usize].kind = BodyKind::Async;
    header.body = s::FunctionBody::GeneratedAsync(body);
    Ok(index)
}
