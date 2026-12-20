struct Sender<T>(T);
impl<T> Sender<T> {
    fn close(self) -> i32 {
        3
    }
}
fn run<T, F: FnOnce(T) -> i32>(x: T, f: F) -> i32 {
    f(x)
}
fn main() {
    let mut value = 5;
    let sender = Sender(&mut value);
    let result = run((), |()| sender.close());
    let _ = sender.close();
    value += 1;
    let _ = 1 / ((result == 3 && value == 6) as u8);
}
