struct ErrorCode(u8);

impl From<u8> for ErrorCode {
    fn from(value: u8) -> Self {
        Self(value + 3)
    }
}

fn positive(value: u8) -> Result<u8, u8> {
    if value == 0 { Err(12) } else { Ok(value) }
}

fn sum(values: &[u8]) -> Result<u16, ErrorCode> {
    let mut sum = 0u16;
    for &value in values {
        sum += positive(value)? as u16;
    }
    Ok(sum)
}

fn transformed(input: Option<u8>) -> Option<u16> {
    Some((input? as u16) + 5)
}

fn main() {
    let valid = sum(&[250, 6, 3]).unwrap_or(0);
    let failure = match sum(&[9, 0, 7]) {
        Ok(_) => 0,
        Err(error) => error.0,
    };
    println!("{valid} {failure} {} {}", transformed(Some(9)).unwrap_or(0), transformed(None).unwrap_or(0));
}
