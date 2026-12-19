// A call returns its tail in a tuple. Every pass around the loop has
// the same potential sources for the slice and different offsets into it.
fn step(s: &[u8]) -> (bool, &[u8]) {
    match s {
        [3, rest @ ..] => (true, rest),
        _ => (false, s),
    }
}

fn walk(mut s: &[u8]) -> u32 {
    let mut count = 0;
    let n = &mut count;
    loop {
        let original = s;
        let (skip, tail) = step(s);
        if skip {
            *n += (original[0] == 0) as u32;
            s = tail;
            continue;
        }
        match s {
            [head, rest @ ..] if *head == 1 => {
                *n += 1;
                let (skip, tail) = step(rest);
                s = if skip { tail } else { rest };
            }
            [head, _, rest @ ..] if *head == 2 => {
                *n += 1;
                let (skip, tail) = step(rest);
                s = if skip { tail } else { rest };
            }
            [head, _, _, rest @ ..] if *head == 3 => {
                *n += 1;
                let (skip, tail) = step(rest);
                s = if skip { tail } else { rest };
            }
            [head, _, _, _, rest @ ..] if *head == 4 => {
                *n += 1;
                let (skip, tail) = step(rest);
                s = if skip { tail } else { rest };
            }
            _ => break,
        }
    }
    *n
}

fn main() {
    let _ = 1 / ((walk(&[2, 7, 1, 3, 1]) == 3) as u32);
}
