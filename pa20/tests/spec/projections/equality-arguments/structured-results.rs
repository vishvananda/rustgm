// `E` occurs only inside the structured result of each equality, never in an
// operand. Once the operand's associated result is known, unifying it with
// the written structure fixes `E` before the callee's `E: Weight` is proved.
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}

trait Source {
    type Item;
    fn item(self) -> Self::Item;
}

trait Weight {
    fn weight(&self) -> u32;
}

impl Weight for u8 {
    fn weight(&self) -> u32 {
        *self as u32
    }
}

struct Wrap<T>(T);

impl<T> Source for Wrap<T> {
    type Item = T;
    fn item(self) -> T {
        self.0
    }
}

struct Pair<T>(T, T);

fn pair_total<E: Weight, S: Source<Item = Pair<E>>>(source: S) -> u32 {
    let pair = source.item();
    pair.0.weight() + pair.1.weight()
}

fn array_total<E: Weight, S: Source<Item = [E; 2]>>(source: S) -> u32 {
    let items = source.item();
    items[0].weight() + items[1].weight()
}

fn tuple_total<E: Weight, S: Source<Item = (E, u8)>>(source: S) -> u32 {
    let (item, extra) = source.item();
    item.weight() + extra as u32
}

fn borrowed_total<'a, E: Weight + 'a, S: Source<Item = &'a Pair<E>>>(source: S) -> u32 {
    let pair = source.item();
    pair.0.weight() + pair.1.weight()
}

fn main() {
    check(pair_total(Wrap(Pair(2u8, 3u8))) == 5);
    check(array_total(Wrap([4u8, 5u8])) == 9);
    check(tuple_total(Wrap((7u8, 1u8))) == 8);
    let pair = Pair(1u8, 3u8);
    check(borrowed_total(Wrap(&pair)) == 4);
}
