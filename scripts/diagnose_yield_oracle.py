from pathlib import Path
import subprocess
import sys

root = Path(sys.argv[1])
variants = {
    "local_gen": """
fn main() {
    let mut steps = gen {
        let a = [[3u32, 4], [5, 6]];
        let v = a[1][{ yield 23; 0 }];
        yield v;
    };
    assert_eq!(steps.next(), Some(23));
    assert_eq!(steps.next(), Some(5));
}
""",
    "static_gen": """
static A: [[u32; 2];2] = [[3, 4], [5, 6]];
fn main() {
    let mut steps = gen {
        let v = A[1][{ yield 23; 0 }];
        yield v;
    };
    assert_eq!(steps.next(), Some(23));
    let mut moved = steps;
    assert_eq!(moved.next(), Some(5));
}
""",
    "static_coroutine": """
use std::{ops::{Coroutine,CoroutineState},pin::Pin};
fn main() {
    let mut steps = #[coroutine] static || {
        let mut a = [[3u32, 4], [5, 6]];
        a[1][{ yield 23; 0 }] = 32;
        a[1][0]
    };
    let mut p = unsafe { Pin::new_unchecked(&mut steps) };
    assert_eq!(p.as_mut().resume(()), CoroutineState::Yielded(23));
    assert_eq!(p.as_mut().resume(()), CoroutineState::Complete(32));
}
""",
    "partial_gen": """
fn main() {
    let mut steps = gen {
        let a = [[3u32, 4], [5, 6]];
        let selected = 1;
        let coord = { yield 23; 0 };
        let v = a[selected][coord];
        yield v;
    };
    assert_eq!(steps.next(), Some(23));
    let mut moved = steps;
    assert_eq!(moved.next(), Some(5));
}
""",
}
for name, source in variants.items():
    path = root / (name + ".rs")
    exe = root / name
    path.write_text("#![feature(gen_blocks,coroutines,coroutine_trait,stmt_expr_attributes)]\n" + source)
    for level in ["0", "2"]:
        command = ["rustc", "--edition=2024", "-Cpanic=abort", f"-Copt-level={level}", path, "-o", exe]
        build = subprocess.run(command, text=True, capture_output=True)
        print(name, level, "build", build.returncode, build.stderr.strip(), flush=True)
        if build.returncode == 0:
            run = subprocess.run([exe], text=True, capture_output=True)
            print(name, level, "run", run.returncode, run.stdout.strip(), run.stderr.strip(), flush=True)
