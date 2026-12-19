// `Block<Core>` is `Cell<u8>`, so it is not `Cell<u16>` (E0308).
use base::{Block, BlockSizeUser, Cell};

struct Core;

impl BlockSizeUser for Core {
    type BlockSize = u8;
}

fn widen(blocks: &[Block<Core>]) -> &[Cell<u16>] {
    blocks
}

fn main() {}
