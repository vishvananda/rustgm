struct Current<'a> {
    count: &'a u8,
    slot: &'a mut u8,
}

fn replace<'a: 'b, 'b>(base: Current<'a>, new: &'b mut u8) -> Current<'b> {
    Current { slot: new, ..base }
}

fn main() {}
