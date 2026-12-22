// An object's bindings (`--object-view`, the unit as `--emit-object`
// compiles it): in a program, which no other unit can name the unnamed
// parts of, a function or a static without a linker name of its own
// binds internally, so the backend may inline it into its callers and
// drop it. The entry and the exported names keep theirs.

static TABLE: [u8; 4] = [3, 5, 7, 11];
static mut CALLS: u32 = 0;

#[unsafe(no_mangle)]
pub static SHARED: u32 = 9;

#[unsafe(no_mangle)]
pub extern "C" fn exported(x: u32) -> u32 {
    x + SHARED
}

fn entry(at: usize) -> u8 {
    unsafe {
        CALLS += 1;
    }
    TABLE[at]
}

fn twice<T: Copy>(x: T) -> [T; 2] {
    [x, x]
}

// Aborts unless `ok`: an index out of the array's bounds.
fn check(ok: bool) -> u8 {
    let slots = [7u8; 1];
    slots[if ok { 0 } else { 1 }]
}

fn main() {
    let pair = twice(entry(2));
    let calls = unsafe { CALLS };
    check(pair[0] as u32 + pair[1] as u32 + exported(1) + calls == 25);
}
