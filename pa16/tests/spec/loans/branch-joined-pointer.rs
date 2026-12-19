// A loan issued on one branch does not reach an access through the pointer
// that the other branch produced, even when the branches join that pointer
// into a tuple or a struct. After the join the pointer is either the
// reborrow or the original reference, never both.

fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}

// One branch reborrows the referent, the other moves the pointer.
fn advance(value: &mut u8, step: bool) -> (u8, &mut u8) {
    let state = &mut *value;
    let (taken, state) = if step { (1, &mut *state) } else { (0, state) };
    *state += taken;
    (taken, state)
}

struct Joined<'a> {
    taken: u8,
    state: &'a mut u8,
}

// The same join through a struct's field.
fn advance_struct(value: &mut u8, step: bool) -> &mut u8 {
    let state = &mut *value;
    let joined = if step {
        Joined {
            taken: 2,
            state: &mut *state,
        }
    } else {
        Joined { taken: 0, state }
    };
    *joined.state += joined.taken;
    joined.state
}

// One branch splits a reborrow of the slice, the other keeps the slice
// whole beside a spare element, as a sparse automaton's state does.
fn split<'a>(
    buffer: &'a mut [u8],
    spare: &'a mut u8,
    is_match: bool,
) -> (&'a mut u8, &'a mut [u8]) {
    let state = &mut *buffer;
    let (first, state) = if is_match {
        match &mut *state {
            [first, rest @ ..] => (first, rest),
            [] => {
                let empty: &mut [u8] = &mut [];
                (spare, empty)
            }
        }
    } else {
        (spare, state)
    };
    let length = state[0];
    if let [_, accel @ ..] = state {
        accel[0] += length;
        (first, accel)
    } else {
        (first, &mut [])
    }
}

fn main() {
    let mut value = 1;
    let (taken, state) = advance(&mut value, true);
    *state += taken;
    check(value == 3);
    let (taken, state) = advance(&mut value, false);
    *state += 1;
    check(taken == 0 && value == 4);

    *advance_struct(&mut value, true) += 1;
    check(value == 7);
    *advance_struct(&mut value, false) += 1;
    check(value == 8);

    let mut buffer = [5, 2, 3, 4];
    let mut spare = 0;
    let (first, accel) = split(&mut buffer, &mut spare, true);
    *first += 1;
    accel[0] += 1;
    check(buffer[0] == 6 && buffer[2] == 6);
    let (first, accel) = split(&mut buffer, &mut spare, false);
    *first += 1;
    accel[0] += 1;
    check(spare == 1 && buffer[1] == 9);
}
