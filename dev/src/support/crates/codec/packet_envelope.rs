//! Standalone source tables never nest inside an earlier scalar/generic envelope.
use super::{
    Interface, MAGIC, PROFILE, Reader, SCHEMA, Writer, decode_dependencies, ordinary_columns,
};
use crate::support::{
    crates::{
        MAX_BYTES,
        generics::{Payload, Work, source::Profile},
    },
    edition::Edition,
};
pub(super) const TAG: u8 = 10;
pub(super) const OPERATIONS_TAG: u8 = 13;
const OPERATIONS_VERSION: u16 = 11;
pub(super) const PROVIDED_TAG: u8 = 11;
const ROW_VERSION: u16 = 0;
const CONTRACT_VERSION: u16 = 1;
const CURRENT_PROVIDED_VERSION: u16 = 2;
const MODULE_CONTRACT_VERSION: u16 = 2;
const AVAILABILITY_VERSION: u16 = 3;
const FEATURE_PREDICATE_VERSION: u16 = 4;
const DEFINITIONS_VERSION: u16 = 5;
const COMPATIBILITY_VERSION: u16 = 6;
const CALLABLE_VERSION: u16 = 7;
const SAFETY_VERSION: u16 = 8;
const CONVERSIONS_VERSION: u16 = 9;
const NOMINALS_VERSION: u16 = 10;
/// Version-ten rows plus explicit Branch/Panic exits; earlier tag-10 versions keep their bytes.
const BRANCHES_VERSION: u16 = 12;
/// Version-twelve rows as stable generic body-IR nodes; tag-10 versions up to twelve keep their bytes.
const BODIES_VERSION: u16 = 13;
/// Body-node rows plus a single authenticated operation trailer.
const BODY_OPERATIONS_VERSION: u16 = 14;
/// The shared body rows in a crate that supplies no source language bindings.
const BOOTSTRAP_BODIES_VERSION: u16 = 15;
/// Checked generated body owners, their constructor and deferred body signatures.
const GENERATED_BODIES_VERSION: u16 = 16;
const CHECKED_CALLS_VERSION: u16 = 17;
const DEFINING_RUST2024: u8 = 0;

pub(super) fn encode(interface: &Interface) -> Result<Vec<u8>, &'static str> {
    let payload = interface
        .generic_payload()
        .ok_or("source envelope lacks its complete payload")?;
    let descriptor = interface
        .source_descriptor()
        .ok_or("source envelope lacks its actual descriptor")?;
    let tag = match descriptor.profile() {
        Profile::Source2024Functions
        | Profile::Source2024FunctionContracts
        | Profile::Source2024ModuleContracts
        | Profile::Source2024ModuleAvailability
        | Profile::Source2024ModuleFeaturePredicates
        | Profile::Source2024ModuleDefinitions
        | Profile::Source2024ModuleCompatibility
        | Profile::Source2024ModuleCallables
        | Profile::Source2024ModuleSafety
        | Profile::Source2024ModuleConversions
        | Profile::Source2024ModuleNominals
        | Profile::Source2024ModuleBranches
        | Profile::Source2024ModuleBodies
        | Profile::Source2024ModuleBodyOperations
        | Profile::Source2024ModuleGeneratedBodies
        | Profile::Source2024ModuleCheckedCalls
        | Profile::Bootstrap2024ModuleBodies => TAG,
        Profile::Source2024ModuleCompilerOperations => OPERATIONS_TAG,
        Profile::Source2024Provided
        | Profile::Source2024ProvidedContracts
        | Profile::Source2024ProvidedCurrent => PROVIDED_TAG,
        Profile::Source2024 => return Err("unpublished source facade has no wire profile"),
    };
    if descriptor.edition() != Edition::Rust2024 || descriptor.identity() != interface.identity() {
        return Err("source envelope changed its actual defining profile/identity");
    }
    let mut out = Writer::source(
        interface
            .base_retained_bytes()
            .saturating_add(payload.retained_bytes()),
    );
    out.bytes(MAGIC)?;
    out.u16(SCHEMA)?;
    out.bytes(&PROFILE[..2])?;
    out.u8(tag)?;
    out.u16(match descriptor.profile() {
        Profile::Source2024ProvidedCurrent => CURRENT_PROVIDED_VERSION,
        Profile::Source2024ModuleFeaturePredicates => FEATURE_PREDICATE_VERSION,
        Profile::Source2024ModuleDefinitions => DEFINITIONS_VERSION,
        Profile::Source2024ModuleCompatibility => COMPATIBILITY_VERSION,
        Profile::Source2024ModuleCallables => CALLABLE_VERSION,
        Profile::Source2024ModuleSafety => SAFETY_VERSION,
        Profile::Source2024ModuleConversions => CONVERSIONS_VERSION,
        Profile::Source2024ModuleNominals => NOMINALS_VERSION,
        Profile::Source2024ModuleBranches => BRANCHES_VERSION,
        Profile::Source2024ModuleBodies => BODIES_VERSION,
        Profile::Source2024ModuleBodyOperations => BODY_OPERATIONS_VERSION,
        Profile::Source2024ModuleGeneratedBodies => GENERATED_BODIES_VERSION,
        Profile::Source2024ModuleCheckedCalls => CHECKED_CALLS_VERSION,
        Profile::Bootstrap2024ModuleBodies => BOOTSTRAP_BODIES_VERSION,
        Profile::Source2024ModuleCompilerOperations => OPERATIONS_VERSION,
        Profile::Source2024ModuleAvailability => AVAILABILITY_VERSION,
        Profile::Source2024ModuleContracts => MODULE_CONTRACT_VERSION,
        Profile::Source2024FunctionContracts | Profile::Source2024ProvidedContracts => {
            CONTRACT_VERSION
        }
        _ => ROW_VERSION,
    })?;
    out.u8(DEFINING_RUST2024)?;
    out.identity(interface.identity())?;
    out.u32(interface.dependencies().len())?;
    for dependency in interface.dependencies() {
        out.identity(dependency)?;
    }
    if descriptor.profile() == Profile::Source2024ProvidedContracts {
        ordinary_columns::encode_provided_contracts(&mut out, descriptor.rows())?;
    } else if tag == PROVIDED_TAG {
        ordinary_columns::encode_provided(&mut out, descriptor.rows())?;
    } else if descriptor.profile().availability() {
        ordinary_columns::encode_module_availability(&mut out, descriptor.rows())?;
    } else if descriptor.profile() == Profile::Source2024ModuleContracts {
        ordinary_columns::encode_module_contracts(&mut out, descriptor.rows())?;
    } else if descriptor.profile() == Profile::Source2024FunctionContracts {
        ordinary_columns::encode_contracts(&mut out, descriptor.rows())?;
    } else {
        ordinary_columns::encode(&mut out, descriptor.rows())?;
    }
    Ok(out.finish())
}
pub(super) fn decode(input: &mut Reader<'_>) -> Result<Interface, &'static str> {
    decode_profile(input, false, false)
}
pub(super) fn decode_provided(input: &mut Reader<'_>) -> Result<Interface, &'static str> {
    decode_profile(input, true, false)
}
pub(super) fn decode_operations(input: &mut Reader<'_>) -> Result<Interface, &'static str> {
    decode_profile(input, false, true)
}
fn decode_profile(
    input: &mut Reader<'_>,
    provided: bool,
    operations: bool,
) -> Result<Interface, &'static str> {
    let version = defining_version(input, provided, operations)?;
    let identity = input.identity()?;
    let dependencies = decode_dependencies(input)?;
    let interface = Interface::new(identity, dependencies, Vec::new())?;
    let base = interface
        .base_retained_bytes()
        .saturating_add(input.retained_prefix());
    if base > MAX_BYTES {
        return Err("source envelope base exceeds retained storage budget");
    }
    let (rows, attributes, modules, contracts, availability) = if !provided
        && availability_version(version)
    {
        let packet = availability_packet(input, base, version)?;
        (
            packet.rows,
            Some(packet.attributes),
            Some(packet.modules),
            None,
            Some(packet.availability),
        )
    } else if provided && version == CONTRACT_VERSION {
        let (rows, attributes, contracts) =
            ordinary_columns::decode_provided_contracts(input, base)?;
        (rows, Some(attributes), None, Some(contracts), None)
    } else if provided {
        (
            ordinary_columns::decode_provided(input, base)?,
            None,
            None,
            None,
            None,
        )
    } else if version == MODULE_CONTRACT_VERSION {
        let (rows, attributes, modules) = ordinary_columns::decode_module_contracts(input, base)?;
        (rows, Some(attributes), Some(modules), None, None)
    } else if version == CONTRACT_VERSION {
        let (rows, attributes) = ordinary_columns::decode_contracts(input, base)?;
        (rows, Some(attributes), None, None, None)
    } else {
        (
            ordinary_columns::decode(input, base)?,
            None,
            None,
            None,
            None,
        )
    };
    if !input.done() {
        return Err("trailing source metadata bytes");
    }
    let mut work = Work {
        steps: input.used_atoms(),
        ..Work::default()
    };
    let payload = if let Some(availability) = availability {
        publish_availability(
            interface.identity(),
            version,
            ordinary_columns::AvailabilityPacket {
                rows,
                attributes: attributes.ok_or("availability advisory columns missing")?,
                modules: modules.ok_or("availability namespace columns missing")?,
                availability,
            },
            base,
            &mut work,
        )?
    } else if let Some(contracts) = contracts {
        Payload::from_source_provided_contracts(
            interface.identity(),
            rows,
            attributes.ok_or("provided advisory completion is missing")?,
            contracts,
            base,
            &mut work,
        )?
    } else if provided && version == CURRENT_PROVIDED_VERSION {
        Payload::from_source_provided(interface.identity(), rows, base, &mut work)?
    } else if provided {
        Payload::from_legacy_source_provided(interface.identity(), rows, base, &mut work)?
    } else if let Some(modules) = modules {
        Payload::from_source_module_contracts(
            interface.identity(),
            rows,
            attributes.ok_or("module advisory columns missing")?,
            modules,
            base,
            &mut work,
        )?
    } else if let Some(attributes) = attributes {
        Payload::from_source_contracts(interface.identity(), rows, attributes, base, &mut work)?
    } else {
        Payload::from_source(interface.identity(), rows, base, &mut work)?
    };
    interface.with_generic_payload(payload)
}

fn availability_version(version: u16) -> bool {
    matches!(
        version,
        AVAILABILITY_VERSION
            | FEATURE_PREDICATE_VERSION
            | DEFINITIONS_VERSION
            | COMPATIBILITY_VERSION
            | CALLABLE_VERSION
            | SAFETY_VERSION
            | CONVERSIONS_VERSION
            | NOMINALS_VERSION
            | OPERATIONS_VERSION
            | BRANCHES_VERSION
            | BODIES_VERSION
            | BODY_OPERATIONS_VERSION
            | GENERATED_BODIES_VERSION
            | CHECKED_CALLS_VERSION
            | BOOTSTRAP_BODIES_VERSION
    )
}
fn publish_availability(
    identity: &crate::support::crates::CrateIdentity,
    version: u16,
    packet: ordinary_columns::AvailabilityPacket,
    base: usize,
    work: &mut Work,
) -> Result<Payload, &'static str> {
    let publish = match version {
        COMPATIBILITY_VERSION => Payload::from_source_module_compatibility,
        CALLABLE_VERSION => Payload::from_source_module_callables,
        SAFETY_VERSION => Payload::from_source_module_safety,
        CONVERSIONS_VERSION => Payload::from_source_module_conversions,
        NOMINALS_VERSION => Payload::from_source_module_nominals,
        BRANCHES_VERSION => Payload::from_source_module_branches,
        BODIES_VERSION => Payload::from_source_module_bodies,
        BODY_OPERATIONS_VERSION => Payload::from_source_module_body_operations,
        GENERATED_BODIES_VERSION => Payload::from_source_module_generated_bodies,
        CHECKED_CALLS_VERSION => Payload::from_source_module_checked_calls,
        BOOTSTRAP_BODIES_VERSION => Payload::from_bootstrap_module_bodies,
        OPERATIONS_VERSION => Payload::from_source_compiler_operations,
        DEFINITIONS_VERSION => Payload::from_source_module_definitions,
        FEATURE_PREDICATE_VERSION => Payload::from_source_module_feature_predicates,
        AVAILABILITY_VERSION => Payload::from_source_module_availability,
        _ => return Err("availability publication requires its actual supported row version"),
    };
    publish(
        identity,
        packet.rows,
        packet.attributes,
        packet.modules,
        packet.availability,
        base,
        work,
    )
}

fn availability_packet(
    input: &mut Reader<'_>,
    base: usize,
    version: u16,
) -> Result<ordinary_columns::AvailabilityPacket, &'static str> {
    match version {
        COMPATIBILITY_VERSION => ordinary_columns::decode_module_compatibility(input, base),
        CALLABLE_VERSION => ordinary_columns::decode_module_callables(input, base),
        SAFETY_VERSION => ordinary_columns::decode_module_safety(input, base),
        CONVERSIONS_VERSION => ordinary_columns::decode_module_conversions(input, base),
        NOMINALS_VERSION => ordinary_columns::decode_module_nominals(input, base),
        BRANCHES_VERSION => ordinary_columns::decode_module_branches(input, base),
        BODIES_VERSION => ordinary_columns::decode_module_bodies(input, base),
        BODY_OPERATIONS_VERSION => ordinary_columns::decode_module_body_operations(
            input,
            base,
            Profile::Source2024ModuleBodyOperations,
        ),
        GENERATED_BODIES_VERSION | CHECKED_CALLS_VERSION => {
            ordinary_columns::decode_module_body_operations(
                input,
                base,
                if version == GENERATED_BODIES_VERSION {
                    Profile::Source2024ModuleGeneratedBodies
                } else {
                    Profile::Source2024ModuleCheckedCalls
                },
            )
        }
        BOOTSTRAP_BODIES_VERSION => ordinary_columns::decode_module_body_operations(
            input,
            base,
            Profile::Bootstrap2024ModuleBodies,
        ),
        OPERATIONS_VERSION => ordinary_columns::decode_compiler_operations(input, base),
        DEFINITIONS_VERSION => ordinary_columns::decode_module_definitions(input, base),
        FEATURE_PREDICATE_VERSION => {
            ordinary_columns::decode_module_feature_predicates(input, base)
        }
        AVAILABILITY_VERSION => ordinary_columns::decode_module_availability(input, base),
        _ => Err("availability packet requires its actual supported row version"),
    }
}

fn defining_version(
    input: &mut Reader<'_>,
    provided: bool,
    operations: bool,
) -> Result<u16, &'static str> {
    let version = input.u16()?;
    if operations {
        if version != OPERATIONS_VERSION || input.u8()? != DEFINING_RUST2024 {
            return Err("unsupported compiler-operation version or edition");
        }
        return Ok(version);
    }
    if (provided
        && !matches!(
            version,
            ROW_VERSION | CONTRACT_VERSION | CURRENT_PROVIDED_VERSION
        )
        || !provided
            && !matches!(
                version,
                ROW_VERSION
                    | CONTRACT_VERSION
                    | MODULE_CONTRACT_VERSION
                    | AVAILABILITY_VERSION
                    | FEATURE_PREDICATE_VERSION
                    | DEFINITIONS_VERSION
                    | COMPATIBILITY_VERSION
                    | CALLABLE_VERSION
                    | SAFETY_VERSION
                    | CONVERSIONS_VERSION
                    | NOMINALS_VERSION
                    | BRANCHES_VERSION
                    | BODIES_VERSION
                    | BODY_OPERATIONS_VERSION
                    | GENERATED_BODIES_VERSION
                    | CHECKED_CALLS_VERSION
                    | BOOTSTRAP_BODIES_VERSION
            ))
        || input.u8()? != DEFINING_RUST2024
    {
        return Err("unsupported source row version or defining edition");
    }
    Ok(version)
}

#[cfg(test)]
#[path = "../../../../tests/invariants/packet_consumers.rs"]
mod tests;

#[cfg(test)]
#[path = "../../../../tests/invariants/domain_artifacts.rs"]
mod module_tests;

#[cfg(test)]
#[path = "../../../../tests/invariants/generated_artifacts.rs"]
mod generated_tests;
