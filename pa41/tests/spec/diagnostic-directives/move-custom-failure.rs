#![feature(diagnostic_on_move)]
#![allow(internal_features)]
#[diagnostic::on_move(
    message = "ownership of {This} was transferred",
    label = "this value already moved",
    note = "take a reference to share it",
)]
struct Ticket(u8);

pub fn use_ticket() -> u8 {
    let ticket = Ticket(42);
    let first = ticket;
    let second = ticket;
    first.0 + second.0
}
