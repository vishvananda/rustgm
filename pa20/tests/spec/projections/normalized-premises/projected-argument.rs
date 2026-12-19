fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
struct Cell<T> {
    value: T,
}
trait View<T> {
    fn view(&self) -> &T;
}
// The rand_core 0.6 block shape: the member's declared bound names
// `Self::Item`, and the impl repeats it at the item's known result.
trait Source {
    type Item;
    type Results: View<Cell<Self::Item>>;
    fn fill(&mut self, results: &mut Self::Results);
}
struct Block<R: Source> {
    results: R::Results,
    index: u8,
    core: R,
}
trait Next {
    fn next_value(&mut self) -> u32;
}
impl<R: Source<Item = u32>> Next for Block<R>
where
    <R as Source>::Results: View<Cell<u32>>,
{
    fn next_value(&mut self) -> u32 {
        if self.index > 0 {
            self.core.fill(&mut self.results);
        }
        self.index += 1;
        self.results.view().value
    }
}
fn peek<R: Source<Item = u32>>(results: &R::Results) -> u32
where
    R::Results: View<Cell<u32>>,
{
    results.view().value + View::view(results).value
}
struct Counter {
    step: u32,
}
struct Slot {
    cell: Cell<u32>,
}
impl View<Cell<u32>> for Slot {
    fn view(&self) -> &Cell<u32> {
        &self.cell
    }
}
impl Source for Counter {
    type Item = u32;
    type Results = Slot;
    fn fill(&mut self, results: &mut Slot) {
        results.cell.value += self.step;
    }
}
fn main() {
    let mut block = Block {
        results: Slot { cell: Cell { value: 7 } },
        index: 0,
        core: Counter { step: 5 },
    };
    check(block.next_value() == 7);
    check(block.next_value() == 12);
    check(peek::<Counter>(&block.results) == 24);
}
