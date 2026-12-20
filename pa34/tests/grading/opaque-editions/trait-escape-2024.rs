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

fn main() {
    let view;
    {
        let slot = Slot(17);
        view = slot.view();
    }
    let _ = 1 / ((view.read() == 17) as u8);
}
