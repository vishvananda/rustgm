fn reserve(next: &mut u32) -> Result<u32, String> {
    *next += 1;
    Ok(*next)
}

fn fill(make: &mut impl FnMut() -> Result<u32, String>) -> Result<u32, String> {
    let first = make()?;
    let second = make()?;
    Ok(first + second)
}

fn fill_pair(next: &mut u32, limit: u32) -> Result<u32, String> {
    let mut fresh = || {
        let id = reserve(next)?;
        if id <= limit {
            return Ok(id);
        }
        #[cfg(wrong_error)]
        let error = 1u8;
        #[cfg(not(wrong_error))]
        let error = "full".into();
        Err(error)
    };
    fill(&mut fresh)
}

fn main() {
    let mut next = 0;
    assert_eq!(fill_pair(&mut next, 3), Ok(3));
    assert_eq!(fill_pair(&mut next, 3), Err(String::from("full")));
    assert_eq!(next, 4);
}
