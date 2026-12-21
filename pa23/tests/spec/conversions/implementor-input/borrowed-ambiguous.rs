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

impl Score for &u16 {
    fn score(&self) -> u8 {
        **self as u8
    }
}

fn main() {
    let pair = Choices(12, 7);
    let _ = score(&pair.select());
}
