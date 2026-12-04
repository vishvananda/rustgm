//! A helper attribute is inert only inside the item whose derive registers
//! it; on another item it names no attribute.
#[derive(probe::Describe)]
#[describe(registered)]
struct Registered;

#[describe(elsewhere)]
struct Elsewhere;

fn main() {
    let _ = (Registered, Elsewhere, DESCRIBE_REGISTERED);
}
