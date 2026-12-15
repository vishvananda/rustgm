fn shorten<'a, 'b>(value: &'a u8) -> &'b u8
where
    'a: 'b,
{
    value as _
}

#[cfg(escape)]
fn escape<'a>(value: &'a u8) -> &'static u8 {
    value as _
}

#[cfg(mutable)]
fn mutable(value: &u8) -> &mut u8 {
    value as _
}

fn delayed<'a, 'b>(value: &'a u8) -> &'b u8
where
    'a: 'b,
{
    let result = value as _;
    result
}

fn main() {}
