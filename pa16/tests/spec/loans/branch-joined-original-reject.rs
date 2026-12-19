// The joined pointer comes from `state` on both branches, so a new mutable
// borrow of `*value` conflicts with the reborrow it is derived from.
fn advance(value: &mut u8, step: bool) -> u8 {
    let state = &mut *value;
    let (taken, state) = if step { (1, &mut *state) } else { (0, state) };
    let again = &mut *value;
    *again += 1;
    *state += taken;
    taken
}

fn main() {
    let mut value = 1;
    let _ = advance(&mut value, true);
}
