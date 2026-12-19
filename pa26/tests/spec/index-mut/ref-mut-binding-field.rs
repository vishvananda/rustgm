// regex-automata's NFA builder patches a state in place through a `ref mut`
// field binding over an indexed collection, as in
// `match self.states[from] { State::Empty { ref mut next } => .. }`. The
// overloaded index selects `IndexMut`, also behind a `&mut` parameter.
use core::ops::{Index, IndexMut};

fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}

enum State {
    Empty { next: usize },
    Union { alternates: [usize; 2], count: usize },
    Fail,
}

struct States {
    items: [State; 3],
}

impl Index<usize> for States {
    type Output = State;
    fn index(&self, id: usize) -> &State {
        &self.items[id]
    }
}

impl IndexMut<usize> for States {
    fn index_mut(&mut self, id: usize) -> &mut State {
        &mut self.items[id]
    }
}

struct Builder {
    states: States,
}

impl Builder {
    fn patch(&mut self, from: usize, to: usize) -> bool {
        match self.states[from] {
            State::Empty { ref mut next } => {
                *next = to;
                true
            }
            State::Union {
                ref mut alternates,
                ref mut count,
            } => {
                alternates[*count] = to;
                *count += 1;
                true
            }
            State::Fail => false,
        }
    }

    fn target(&self, id: usize) -> usize {
        match self.states[id] {
            State::Empty { next } => next,
            State::Union { alternates, count } => alternates[0] * 10 + alternates[1] + count * 100,
            State::Fail => 99,
        }
    }
}

fn reset(states: &mut States, id: usize) {
    match states[id] {
        State::Empty { ref mut next } => *next = 0,
        _ => {}
    }
}

fn main() {
    let (zero, one, two): (usize, usize, usize) = (0, 1, 2);
    let mut builder = Builder {
        states: States {
            items: [
                State::Empty { next: 0 },
                State::Union { alternates: [0, 0], count: 0 },
                State::Fail,
            ],
        },
    };
    check(builder.patch(zero, two));
    check(builder.patch(one, zero) && builder.patch(one, two));
    check(!builder.patch(two, zero));
    check(builder.target(zero) == 2 && builder.target(one) == 202 && builder.target(two) == 99);
    reset(&mut builder.states, zero);
    check(builder.target(zero) == 0);
}
