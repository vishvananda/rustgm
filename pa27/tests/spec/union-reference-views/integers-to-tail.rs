// An integer address has no allocation for a wrapper reference to view.
#[repr(transparent)]
struct Raw {
    text: str,
}

union Words<'a> {
    words: [usize; 2],
    raw: &'a Raw,
}

const RAW: &Raw = unsafe { Words { words: [8, 4] }.raw };

fn main() {
    let _ = &RAW.text;
}
