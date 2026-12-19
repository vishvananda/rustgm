// `Block` comes from another crate, so its application here is the first to
// know `B`. With `Core: BlockSizeUser<BlockSize = u8>`, `Block<Core>` is
// `Cell<u8>` in a signature, a local annotation, an impl of the provider's
// trait and a call of its generic function.
use base::{Block, BlockSizeUser, Cell, UpdateCore, first};

fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}

struct Core {
    sum: u8,
}

impl BlockSizeUser for Core {
    type BlockSize = u8;
}

impl UpdateCore for Core {
    fn update_blocks(&mut self, blocks: &[Block<Self>]) {
        let cells: &[Cell<u8>] = blocks;
        let mut index = 0;
        while index < blocks.len() {
            self.sum += cells[index].0;
            index += 1;
        }
    }
}

fn last(blocks: &[Block<Core>]) -> &Cell<u8> {
    &blocks[blocks.len() - 1]
}

struct Held {
    block: Block<Core>,
}

fn main() {
    let blocks = [Cell(1u8), Cell(2u8), Cell(4u8)];
    let mut core = Core { sum: 0 };
    core.update_blocks(&blocks);
    check(core.sum == 7);
    check(last(&blocks).0 == 4);
    let block: &Cell<u8> = first::<Core>(&blocks);
    check(block.0 == 1);
    let held = Held { block: Cell(9u8) };
    check(held.block.0 == 9);
}
