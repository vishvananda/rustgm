#![feature(diagnostic_on_move)]
#![allow(internal_features)]

#[diagnostic::on_move(message = "the ticket moved")]
pub struct Ticket(u8);

pub fn value(flag: bool) -> u8 {
    let ticket: Ticket;
    if flag {
        ticket = Ticket(7);
    }
    ticket.0
}
