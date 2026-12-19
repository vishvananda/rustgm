pub fn add(left: u64, right: u64) -> u64 {
    left + right
}

#[test]
fn top_level() {
    assert_eq!(add(1, 1), 2);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_works() {
        let result = add(2, 2);
        assert_eq!(result, 4);
    }

    #[test]
    fn it_fails() {
        assert_eq!(add(2, 2), 5, "math is broken");
    }

    #[test]
    #[ignore = "slow"]
    fn ignored_with_reason() {}

    #[test]
    #[ignore]
    fn ignored_plain() {
        panic!("never runs");
    }

    #[test]
    #[should_panic(expected = "boom")]
    fn panics_as_expected() {
        panic!("boom here");
    }

    #[test]
    #[should_panic]
    fn panics_plain() {
        let v: Vec<u8> = Vec::new();
        let _ = v[3];
    }

    #[test]
    #[should_panic = "other"]
    fn panics_wrong_message() {
        panic!("boom");
    }

    #[test]
    fn returns_ok() -> Result<(), String> {
        Ok(())
    }

    #[test]
    fn returns_err() -> Result<(), String> {
        Err("bad".to_string())
    }

    mod nested {
        #[test]
        fn deep() {
            println!("captured output");
        }

        mod deeper {
            #[test]
            fn deepest() {}
        }
    }
}
