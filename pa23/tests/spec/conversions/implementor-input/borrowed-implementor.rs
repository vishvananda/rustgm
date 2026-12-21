trait Select<T> {
    fn select(&self) -> &T;
}

struct Choices(u16, u8);

impl Select<u16> for Choices {
    fn select(&self) -> &u16 {
        &self.0
    }
}

impl Select<u8> for Choices {
    fn select(&self) -> &u8 {
        &self.1
    }
}

trait Score {
    fn score(&self) -> u8;
}

impl Score for &u8 {
    fn score(&self) -> u8 {
        **self
    }
}

fn score(x: &dyn Score) -> u8 {
    x.score()
}

fn main() {
    let pair = Choices(12, 7);
    verify(score(&pair.select()) == 7);
    let selected = pair.select();
    verify(score(&selected) == 7);
}

fn verify(ok: bool) {
    let _ = 1 / (ok as u8);
}
