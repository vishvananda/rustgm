pub fn double(x: u32) -> u32 {
    x * 2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doubles() {
        assert_eq!(double(4), 8);
    }

    #[test]
    #[ignore]
    fn slow() {}
}

#[cfg(test)]
mod generated;
