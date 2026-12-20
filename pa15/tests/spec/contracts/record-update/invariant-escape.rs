struct Current<'a> {
    count: u8,
    slot: &'a mut &'a u8,
}

fn replace<'a, 'b>(base: Current<'a>, new: &'b mut &'b u8) -> Current<'b> {
    Current {
        count: **new,
        ..base
    }
}

fn main() {}
