pub fn test(value: &mut u8) {
    let refs = [value; 1];
    *refs[0] = 1;
    #[cfg(reuse)]
    {
        *value = 2;
    }
}
