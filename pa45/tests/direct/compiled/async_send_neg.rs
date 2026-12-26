use std::future::Future;

fn assert_send<F: Future + Send>(f: F) -> F {
    f
}

fn main() {
    let _ = assert_send(async_send_dep::non_send_val());
}
