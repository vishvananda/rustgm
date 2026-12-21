use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;

static LOG: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

fn record(tag: &'static str) {
    LOG.lock().unwrap().push(tag);
}

struct Mark(&'static str);

impl Drop for Mark {
    fn drop(&mut self) {
        record(self.0);
    }
}

struct Bomb(&'static str);

impl Drop for Bomb {
    fn drop(&mut self) {
        record(self.0);
        panic!("drop bomb: {}", self.0);
    }
}

#[allow(dead_code)]
enum SinglePayload {
    Empty,
    Quiet(Mark),
    Explode(Bomb),
    Scalar(u64),
}

#[allow(dead_code)]
enum MultiPayload {
    Empty,
    Single(Mark),
    Pair(Bomb, Mark),
}

enum WithDrop {
    Full(Mark),
    Empty,
}

impl Drop for WithDrop {
    fn drop(&mut self) {
        if let Self::Full(mark) = self {
            assert_eq!(mark.0, "field");
            record("owner");
            panic!("owner");
        }
    }
}

#[inline(never)]
fn drop_single(value: SinglePayload) {
    drop(value);
}

#[inline(never)]
fn drop_multi(value: MultiPayload) {
    drop(value);
}

#[inline(never)]
fn nested_cleanups(panic_after: bool) {
    let _a = Mark("outer");
    {
        let _b = Mark("mid");
        {
            let _c = Mark("inner");
            if panic_after {
                panic!("nested");
            }
        }
    }
}

fn main() {
    std::panic::set_hook(Box::new(|_| {}));
    // Single-payload enum drop propagates a payload destructor panic cleanly.
    LOG.lock().unwrap().clear();
    let err = catch_unwind(AssertUnwindSafe(|| {
        drop_single(SinglePayload::Explode(Bomb("single-bomb")));
    }))
    .unwrap_err();
    let msg = err.downcast_ref::<String>().unwrap();
    assert_eq!(msg, "drop bomb: single-bomb");
    assert_eq!(*LOG.lock().unwrap(), vec!["single-bomb"]);

    LOG.lock().unwrap().clear();
    drop_single(SinglePayload::Quiet(Mark("quiet")));
    drop_single(SinglePayload::Empty);
    drop_single(SinglePayload::Scalar(7));
    assert_eq!(*LOG.lock().unwrap(), vec!["quiet"]);

    // Multi-payload enum variant must still drop sibling fields when the first
    // field's destructor unwinds.
    LOG.lock().unwrap().clear();
    let err = catch_unwind(AssertUnwindSafe(|| {
        drop_multi(MultiPayload::Pair(Bomb("pair-bomb"), Mark("pair-tail")));
    }))
    .unwrap_err();
    let msg = err.downcast_ref::<String>().unwrap();
    assert_eq!(msg, "drop bomb: pair-bomb");
    assert_eq!(*LOG.lock().unwrap(), vec!["pair-bomb", "pair-tail"]);

    LOG.lock().unwrap().clear();
    drop_multi(MultiPayload::Single(Mark("only")));
    drop_multi(MultiPayload::Empty);
    assert_eq!(*LOG.lock().unwrap(), vec!["only"]);

    // A custom destructor adds work before the single payload is dropped.
    LOG.lock().unwrap().clear();
    let err = catch_unwind(|| drop(WithDrop::Full(Mark("field")))).unwrap_err();
    assert_eq!(*err.downcast_ref::<&str>().unwrap(), "owner");
    drop(WithDrop::Empty);
    assert_eq!(*LOG.lock().unwrap(), vec!["owner", "field"]);

    // Multiple cleanup regions preserve LIFO drop order while unwinding.
    LOG.lock().unwrap().clear();
    let err = catch_unwind(|| nested_cleanups(true)).unwrap_err();
    assert_eq!(*err.downcast_ref::<&str>().unwrap(), "nested");
    assert_eq!(*LOG.lock().unwrap(), vec!["inner", "mid", "outer"]);

    LOG.lock().unwrap().clear();
    nested_cleanups(false);
    assert_eq!(*LOG.lock().unwrap(), vec!["inner", "mid", "outer"]);
}
