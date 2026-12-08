use std::io::Write;

fn main() {
    std::panic::set_hook(Box::new(|info| {
        let payload = info.payload();
        let message = payload
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| payload.downcast_ref::<&str>().copied())
            .unwrap_or("<wrong payload>");
        let location = info.location().expect("panic caller location");
        let mut output = std::io::stdout().lock();
        writeln!(output, "{}: {}", location.line(), message).unwrap();
        output.flush().unwrap();
    }));

    let actual = std::hint::black_box(7);
    assert_eq!(actual, 9, "actual={actual:04x}");
}
