// `Block<Core>` requires `Core: BlockSizeUser` where it is used (E0277).
use base::{Block, Cell};

struct Core;

fn read(block: &Block<Core>) -> &Cell<u8> {
    block
}

fn main() {}
