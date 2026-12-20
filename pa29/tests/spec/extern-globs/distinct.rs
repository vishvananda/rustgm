pub extern crate upstream;

mod prelude {
    pub use upstream as numbers;
}

mod imports {
    pub use crate::prelude::*;
    pub use bridge::exports::*;
}

use imports::*;
use numbers::value;

fn main() {
    if value(38) != 42 {
        let _ = fail(0);
    }
}

fn fail(zero: u8) -> u8 {
    1 / zero
}
