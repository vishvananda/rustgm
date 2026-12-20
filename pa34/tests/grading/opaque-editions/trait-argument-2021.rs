trait View {
    fn read(&self) -> u8;
}

struct Slot(u8);

impl View for &Slot {
    fn read(&self) -> u8 {
        self.0
    }
}

trait Source {
    fn view(outer: &Slot) -> impl View;
}

impl Source for Slot {
    fn view(outer: &Slot) -> impl View {
        outer
    }
}

fn main() {
    let slot = Slot(17);
    let view = <Slot as Source>::view(&slot);
    let _ = 1 / ((view.read() == 17) as u8);
}
