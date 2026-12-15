fn shorten<'a, 'b>(value: &'a u8) -> &'b u8
where
    'a: 'b,
{
    value as &'b u8
}

#[cfg(escape)]
fn escape<'a>(value: &'a u8) -> &'static u8 {
    value as &'b u8
}

#[cfg(mutable)]
fn mutable(value: &u8) -> &mut u8 {
    value as &'b u8
}

fn delayed<'a, 'b>(value: &'a u8) -> &'b u8
where
    'a: 'b,
{
    let result = value as &'b u8;
    result
}

fn main() {}
