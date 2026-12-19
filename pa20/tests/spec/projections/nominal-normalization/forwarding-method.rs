// digest's `CtOutWrapper` forwards `update_blocks(&mut self, blocks:
// &[Block<Self>])` to its inner core. In the wrapper's impl, `Block<Self>` is
// `Block<Wrapper<T>>`, which the wrapper's `BlockSizeUser` impl normalizes to
// the inner core's `Block<T>`.
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}

struct Array<N>(N);

trait BlockSizeUser {
    type BlockSize;
}

type Block<B> = Array<<B as BlockSizeUser>::BlockSize>;

struct Wrapper<T>(T);

trait UpdateCore: BlockSizeUser {
    fn update_blocks(&mut self, blocks: &[Block<Self>]);
}

impl<T: UpdateCore> BlockSizeUser for Wrapper<T> {
    type BlockSize = T::BlockSize;
}

impl<T: UpdateCore> UpdateCore for Wrapper<T> {
    fn update_blocks(&mut self, blocks: &[Block<Self>]) {
        self.0.update_blocks(blocks);
    }
}

impl<T: UpdateCore> Wrapper<T> {
    fn last(blocks: &[Block<Self>]) -> &Block<T> {
        &blocks[blocks.len() - 1]
    }
}

struct Sum(u8);

impl BlockSizeUser for Sum {
    type BlockSize = u8;
}

impl UpdateCore for Sum {
    fn update_blocks(&mut self, blocks: &[Block<Self>]) {
        let mut index = 0;
        while index < blocks.len() {
            self.0 += blocks[index].0;
            index += 1;
        }
    }
}

fn main() {
    let blocks = [Array(1u8), Array(2u8), Array(3u8)];
    let mut core = Wrapper(Sum(0));
    core.update_blocks(&blocks);
    check(core.0.0 == 6);
    check(Wrapper::<Sum>::last(&blocks).0 == 3);
}
