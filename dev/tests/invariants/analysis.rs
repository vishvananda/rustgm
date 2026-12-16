#[test]
fn in_memory_analysis_reuses_the_checked_crate_and_keeps_inputs_isolated()
-> Result<(), Box<dyn std::error::Error>> {
    let text = "#[must_use] fn value()->u8{3} fn main(){value();}";
    let checked = crate::analyze(text)?;
    let (code, warning) = checked
        .warnings()
        .next()
        .ok_or("missing must-use warning")?;
    assert_eq!(code, crate::WarningCode::UnusedMustUse);
    assert!(warning.starts_with("warning[unused_must_use]: file 0: "));
    let mut first = Vec::new();
    checked.write_types(&mut first)?;
    let mut counts = Vec::new();
    checked.write_counts(&mut counts)?;
    assert!(first.ends_with(&[b"eof ", counts.as_slice()].concat()));
    assert!(crate::analyze("fn bad()->u32 {false}").is_err());
    assert!(crate::analyze("const VAR:&str=env!(\"PATH\");").is_err());
    assert!(crate::analyze("mod missing;").is_err());
    let mut again = Vec::new();
    checked.write_types(&mut again)?;
    assert_eq!(first, again);
    assert_eq!(checked.warnings().count(), 1);
    Ok(())
}
