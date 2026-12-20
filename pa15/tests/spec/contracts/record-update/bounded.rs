struct Current<'a> {
    count: u8,
    slot: &'a mut u8,
}

fn replace<'a: 'b, 'b>(base: Current<'a>, new: &'b mut u8) -> Current<'b> {
    Current {
        count: *new,
        ..base
    }
}

fn main() {}
