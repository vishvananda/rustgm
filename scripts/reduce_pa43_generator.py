"""Run the failing authored generator shape without rebuilding the std graph."""
from pathlib import Path
import sys

output = Path(sys.argv[1])
provider = Path("pa43/tests/spec/generator-resume/native.rs").read_text()
prefix, marker, _ = provider.partition('unsafe extern "C"')
if not marker or not prefix.endswith("}\n\n"):
    raise ValueError("the checked generator provider changed")
output.write_text(prefix + """
use provider::{Iterator, Maybe};

fn main() {
    let pair = (91u8, 23u8);
    let mut outer = gen move {
        let value = {
            let mut child = gen move { yield pair.1; };
            match child.next() {
                Maybe::Some(value) => value,
                Maybe::None => 0u8,
            }
        };
        yield value;
        yield pair.0;
    };
    let _ = outer.next();
    let _ = outer.next();
    let _ = outer.next();
}
""")
