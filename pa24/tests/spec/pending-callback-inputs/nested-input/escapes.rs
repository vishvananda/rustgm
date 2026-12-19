fn main() {
    let mut saved: Option<&u16> = None;
    {
        let mut remember = |value| {
            let mut save = || saved = Some(value);
            save();
        };
        let local = 3u16;
        remember(&local);
    }
    if let Some(r) = saved {
        let _ = *r;
    }
}
