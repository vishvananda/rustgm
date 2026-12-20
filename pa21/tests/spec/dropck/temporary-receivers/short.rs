trait Read {
    fn any(&mut self) -> bool;
}
struct Token<'a>(&'a u8);
struct View<'a>(&'a u8);
impl Read for Token<'_> {
    fn any(&mut self) -> bool {
        *self.0 == 0
    }
}

impl Drop for Token<'_> {
    fn drop(&mut self) {
        let _ = 1u32 / ((*self.0 == 42) as u32);
    }
}

fn history(x: &u8) -> View<'_> {
    View(x)
}
impl<'a> View<'a> {
    fn picks(&self) -> impl Read + 'a {
        Token(self.0)
    }
}

fn ask(x: &u8) -> bool {
    let mut p;
    {
        let n = 2;
        let parent = history(&n);
        p = parent.picks();
    }
    !p.any()
}

fn main() {
    let x = 42u8;
    let _ = 1u32 / (ask(&x) as u32);
}
