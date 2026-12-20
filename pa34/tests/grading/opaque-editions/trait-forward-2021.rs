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
    fn view(&self) -> impl View;
}

impl Source for Slot {
    fn view(&self) -> impl View {
        self
    }
}

struct Pair<T>(T, T);

impl<T: Source> Source for Pair<T> {
    fn view(&self) -> impl View {
        self.1.view()
    }
}

fn main() {
    let pair = Pair(Slot(4), Slot(17));
    let view = pair.view();
    let _ = 1 / ((view.read() == 17) as u8);
}
