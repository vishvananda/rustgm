struct Raw(*const u8);

struct Shared {
    raw: Raw,
    count: u8,
}

static SHARED: Shared = Shared {
    raw: Raw(0 as *const u8),
    count: 3,
};

fn main() {
    let _ = SHARED.count;
}
