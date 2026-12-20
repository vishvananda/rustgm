struct Current<'a> {
    count: u8,
    slot: &'a u8,
}

fn replace<'a, 'b>(base: Current<'a>, new: &'b u8) -> Current<'b> {
    Current { slot: new, ..base }
}

fn main() {}
