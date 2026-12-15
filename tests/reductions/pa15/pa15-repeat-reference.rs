pub fn read(first: &u8, second: &u8) -> u8 {
    let mut refs = [first; 2];
    refs[0] = second;
    *refs[0]
}

#[cfg(escape)]
pub fn escape<'a>(first: &'a u8, second: &u8) -> &'a u8 {
    let mut refs = [first; 2];
    refs[0] = second;
    refs[0]
}

pub fn replace(first: &mut u8, second: &mut u8) {
    let mut refs = [first; 1];
    refs[0] = second;
    *refs[0] = 1;
}
