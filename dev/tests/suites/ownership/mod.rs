//! Maintainer integration suites for ownership.
#[path = "../../harness/compiler.rs"]
pub(crate) mod compiler;
#[path = "../../harness/executable.rs"]
pub(crate) mod executable;
#[path = "../../harness/observed_program.rs"]
pub(crate) mod observed_program;
#[path = "../../place_mentions.rs"]
mod place_mentions;
#[path = "../../helpers/qualify.rs"]
pub(crate) mod qualify;
#[path = "../../unsized_calls.rs"]
mod unsized_calls;
#[path = "../../waived_attributes.rs"]
mod waived_attributes;
