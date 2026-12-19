// When the step branch reborrows `*state` and the other branch joins a spare
// pointer, a shared read of `*state` after the join still conflicts with the
// step branch's reborrow, which the joined pointer may hold.
fn advance<'a>(state: &'a mut u8, spare: &'a mut u8, step: bool) -> u8 {
    let (taken, joined) = if step { (1, &mut *state) } else { (0, spare) };
    let seen = &*state;
    *joined += taken;
    *seen
}

fn main() {
    let mut value = 1;
    let mut spare = 2;
    let _ = advance(&mut value, &mut spare, true);
}
