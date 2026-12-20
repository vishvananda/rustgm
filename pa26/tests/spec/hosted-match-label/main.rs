fn fallback() -> &'static str {
    "default"
}

fn select(key: u8, local: Option<String>) -> Option<String> {
    let label = fallback();
    let read = |key: u8| {
        Some(key).and_then(|kind| {
            let selected = match kind {
                0 => Some(label),
                1 => Some(local.as_deref()?),
                _ => None,
            };
            #[cfg(escape)]
            let _: Option<&'static str> = selected;
            selected.map(str::to_owned)
        })
    };
    read(key)
}

fn main() {
    assert_eq!(select(0, None).as_deref(), Some("default"));
    assert_eq!(
        select(1, Some(String::from("custom"))).as_deref(),
        Some("custom")
    );
    assert_eq!(select(1, None), None);
    assert_eq!(select(2, None), None);
}
