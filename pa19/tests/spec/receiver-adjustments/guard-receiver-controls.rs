struct Counter(u32);
impl Counter {
    fn get(&self) -> u32 {
        self.0
    }
    fn bump(&mut self) -> bool {
        self.0 += 1;
        true
    }
    fn add(&mut self, n: u32) -> bool {
        self.0 += n;
        true
    }
}
enum Slot {
    Full(Counter),
    Empty,
}
fn shared(slot: &mut Slot) -> u32 {
    match slot {
        Slot::Full(inner) if inner.get() > 0 => 1,
        Slot::Full(_) | Slot::Empty => 0,
    }
}
fn unrelated(slot: &mut Slot, mut other: Counter) -> u32 {
    match slot {
        Slot::Full(inner) if other.bump() && inner.get() < other.get() => 1,
        Slot::Full(_) | Slot::Empty => 0,
    }
}
fn two_phase(slot: &mut Slot, mut other: Counter) -> u32 {
    match slot {
        Slot::Full(inner) if other.add(other.get() + inner.get()) => other.0,
        Slot::Full(_) | Slot::Empty => 0,
    }
}
fn two_phase_reads_tested(counter: Counter, mut other: Counter) -> u32 {
    match counter.0 {
        1 if other.add(counter.0) => other.0,
        _ => 0,
    }
}
fn guard_local(slot: &mut Slot) -> u32 {
    match slot {
        Slot::Full(inner)
            if {
                let mut copy = Counter(inner.get());
                copy.bump()
            } =>
        {
            1
        }
        Slot::Full(_) | Slot::Empty => 0,
    }
}
fn disjoint(mut pair: (u32, Counter)) -> u32 {
    match pair.0 {
        1 if pair.1.bump() => pair.1.0,
        _ => 0,
    }
}
fn after_guard(slot: &mut Slot) -> u32 {
    match slot {
        Slot::Full(inner) if inner.get() > 0 => {
            inner.bump();
            inner.0
        }
        Slot::Full(_) | Slot::Empty => 0,
    }
}
fn check(v: bool) {
    if !v {
        let _ = fail(0);
    }
}
fn fail(x: u32) -> u32 {
    1 / x
}
fn main() {
    let mut slot = Slot::Full(Counter(1));
    check(shared(&mut slot) == 1);
    check(unrelated(&mut slot, Counter(5)) == 1);
    check(two_phase(&mut slot, Counter(1)) == 3);
    check(two_phase_reads_tested(Counter(1), Counter(4)) == 5);
    check(guard_local(&mut slot) == 1);
    check(disjoint((1, Counter(2))) == 3);
    check(disjoint((2, Counter(2))) == 0);
    check(after_guard(&mut slot) == 2);
    check(after_guard(&mut slot) == 3);
    let mut empty = Slot::Empty;
    check(shared(&mut empty) == 0);
    check(after_guard(&mut empty) == 0);
}
