struct Window<'a, 'b>(&'a u8, &'b u8);

fn pair<'a, 'b>(left: &'a u8, right: &'b u8) -> Window<'a, 'b> {
    (|value| value)(Window(left, right))
}

fn fields<'a, 'b>(left: &'a u8, right: &'b u8) -> (&'a u8, &'b u8) {
    (|value| value)((left, right))
}

fn main() {
    let first = 3;
    let saved = {
        let second = 8;
        let w = pair(&first, &second);
        let (left, right) = fields(w.0, w.1);
        let _ = 1 / ((*right == 8) as u8);
        left
    };
    let _ = 1 / ((*saved == 3) as u8);
}
