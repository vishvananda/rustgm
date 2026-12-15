#![no_std]

pub fn tail_len(first: &[u32]) -> usize {
    let run = || {
        #[cfg(wrong_element)]
        let _ = first.get(1..).unwrap_or(&[false]);
        first.get(1..).unwrap_or(&[]).len()
    };
    run()
}
