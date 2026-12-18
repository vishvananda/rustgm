pub trait Generator {
    type Output;
    fn generate(&mut self, output: &mut Self::Output);
}

pub struct Block<G: Generator> {
    results: G::Output,
    pub core: G,
}

impl<W: Copy, G: Generator<Output = W>> Block<G> {
    pub fn new(core: G, results: W) -> Block<G> {
        Block { results, core }
    }

    pub fn next(&mut self) -> W {
        self.core.generate(&mut self.results);
        self.results
    }
}

pub struct Blocks<G: Generator> {
    results: G::Output,
    index: usize,
    pub core: G,
}

impl<G: Generator> Blocks<G> {
    pub fn raw(core: G, results: G::Output) -> Blocks<G> {
        Blocks { results, index: 0, core }
    }
}

impl<W: Copy, const N: usize, G: Generator<Output = [W; N]>> Blocks<G> {
    pub fn new(core: G, fill: W) -> Blocks<G> {
        Blocks { results: [fill; N], index: N, core }
    }

    pub fn next_word(&mut self) -> W {
        if self.index >= N {
            self.core.generate(&mut self.results);
            self.index = 0;
        }
        let value = self.results[self.index];
        self.index += 1;
        value
    }
}
