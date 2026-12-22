struct Window<'a, 'b>(&'a u8, &'b u8);

fn pair<'a, 'b>(left: &'a u8, right: &'b u8) -> Window<'b, 'a> {
    (|value| value)(Window(left, right))
}

fn main() {}
