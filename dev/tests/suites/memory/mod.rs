//! Maintainer integration suites for memory.
#[path = "../../array_fragments.rs"]
mod array_fragments;
#[path = "../../c_enum_bytes.rs"]
mod c_enum_bytes;
#[path = "../../captured_values.rs"]
mod captured_values;
#[path = "../../harness/checked_sources.rs"]
pub(crate) mod checked_sources;
#[path = "../../harness/compiler.rs"]
pub(crate) mod compiler;
#[path = "../../helpers/differential_cases.rs"]
pub(crate) mod differential_cases;
#[path = "../../enum_bytes.rs"]
mod enum_bytes;
#[path = "../../fragment_ranges.rs"]
mod fragment_ranges;
#[path = "../../hidden_values.rs"]
mod hidden_values;
#[path = "../../image_storage.rs"]
mod image_storage;
#[path = "../../intrinsic_backend.rs"]
mod intrinsic_backend;
#[path = "../../harness/native_references.rs"]
pub(crate) mod native_references;
#[path = "../../offset_intrinsics.rs"]
mod offset_intrinsics;
#[path = "../../option_storage.rs"]
mod option_storage;
#[path = "../../owned_transfers.rs"]
mod owned_transfers;
#[path = "../../payload_enum_bytes.rs"]
mod payload_enum_bytes;
#[path = "../../pointer_addresses.rs"]
mod pointer_addresses;
#[path = "../../pointer_constants.rs"]
mod pointer_constants;
#[path = "../../provenance_reads.rs"]
mod provenance_reads;
#[path = "../../helpers/qualify.rs"]
pub(crate) mod qualify;
#[path = "../../reachable_storage.rs"]
mod reachable_storage;
#[path = "../../reference_alignment.rs"]
mod reference_alignment;
#[path = "../../relocation_transport.rs"]
mod relocation_transport;
#[path = "../../rust_enum_storage.rs"]
mod rust_enum_storage;
#[path = "../../tagless_enum_bytes.rs"]
mod tagless_enum_bytes;
#[path = "../../wide_enum_bytes.rs"]
mod wide_enum_bytes;
