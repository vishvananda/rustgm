struct Window<'a, 'b>(&'a u8, &'b u8);

fn pair(left: &u8) -> Window<'_, '_> {
    let right = 9;
    (|value| value)(Window(left, &right))
}

fn main() {}
