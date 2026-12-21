fn value(s: Option<String>) -> Result<Option<u32>, Box<dyn std::error::Error>> {
    let n: Option<u32> = s.map(|s| s.parse()).transpose()?;
    Ok(n)
}
#[cfg(wrong)]
fn invalid(s: Option<String>) -> Result<Option<u32>, Box<dyn std::error::Error>> {
    let n: Option<u32> = s.map(|s| s.parse::<u64>()).transpose()?;
    Ok(n)
}
fn main() {
    println!("{:?}", value(Some("123".into())).unwrap());
    println!("{:?}", value(None).unwrap());
    println!("{}", value(Some("bad".into())).is_err());
}
