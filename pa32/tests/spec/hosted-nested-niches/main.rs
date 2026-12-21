use std::mem::size_of;

#[derive(Clone, Copy)]
enum Token {
    Byte(u8),
    Wide(u16),
}

#[derive(Clone, Copy)]
struct Window {
    entries: [Option<(Token, Token)>; 2],
    base: u32,
}

#[derive(Clone, Copy)]
struct Block {
    id: u64,
    span: Window,
    kind: u8,
}

enum Request {
    Full {
        row: u32,
        index: u64,
        active: bool,
        kind: u8,
        key: u16,
    },
    Short(u8, u32),
    Empty,
}

#[repr(C)]
struct Fixed {
    start: u32,
    window: Window,
}

const WINDOW: Window = Window {
    entries: [Some((Token::Wide(90), Token::Byte(7))), None],
    base: 4,
};
const BLOCKS: [Option<Block>; 2] = [
    Some(Block {
        id: 3,
        span: WINDOW,
        kind: 1,
    }),
    None,
];

#[inline(never)]
fn read(request: Request) -> u64 {
    match request {
        Request::Full {
            row,
            index,
            active,
            kind,
            key,
        } => u64::from(row) + index + u64::from(active) + u64::from(kind) + u64::from(key),
        Request::Short(a, b) => u64::from(a) + u64::from(b),
        Request::Empty => 1,
    }
}

fn main() {
    let mut total = 0;
    for block in BLOCKS {
        if let Some(block) = block {
            total += block.id + u64::from(block.kind) + u64::from(block.span.base);
            for pair in block.span.entries {
                match pair {
                    Some((Token::Wide(a), Token::Byte(b))) => total += u64::from(a) + u64::from(b),
                    None => total += 1,
                    _ => unreachable!(),
                }
            }
        } else {
            total += 2;
        }
    }
    total += read(Request::Full {
        row: 5,
        index: 10,
        active: true,
        kind: 2,
        key: 9,
    }) + read(Request::Short(3, 7))
        + read(Request::Empty);
    assert_eq!(std::mem::offset_of!(Fixed, start), 0);
    println!(
        "{} {} {} {} {}",
        size_of::<Window>(),
        size_of::<Block>(),
        size_of::<Option<Block>>(),
        size_of::<Request>(),
        total
    );
}
