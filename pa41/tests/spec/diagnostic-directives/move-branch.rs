#![feature(diagnostic_on_move)]
#![allow(internal_features)]

#[diagnostic::on_move(message = "{This} holding {T} might have moved")]
pub struct Ticket<T>(T);

pub fn value(flag: bool, ticket: Ticket<u8>) -> u8 {
    if flag {
        let first = ticket;
        let _ = first.0;
    }
    ticket.0
}
