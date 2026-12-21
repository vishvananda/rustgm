use std::collections::BTreeMap;
use std::sync::Mutex;

fn shareable<T: Send + Sync>() {}

#[cfg(not(wrong))]
type Entry = u64;
#[cfg(wrong)]
type Entry = *const u8;

fn check_string() {
    shareable::<String>();
}

fn main() {
    check_string();
    let entries = Mutex::new(BTreeMap::<u8, Entry>::new());
    std::thread::scope(|scope| {
        let entries = &entries;
        let count = scope.spawn(move || entries.lock().unwrap().len());
        println!("{}", count.join().unwrap());
    });
}
