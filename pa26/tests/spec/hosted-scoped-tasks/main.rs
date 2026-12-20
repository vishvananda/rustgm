use std::io;
use std::sync::Mutex;
use std::thread::{Builder, scope};

fn launch(mut spawn: impl FnMut(String) -> io::Result<()>) -> io::Result<()> {
    spawn(String::from("one"))?;
    spawn(String::from("two"))
}

fn run<W: Fn(String) + Sync>(wrapper: W) -> io::Result<()> {
    scope(|scope| {
        launch(|task| {
            #[cfg(borrow_task)]
            Builder::new().spawn_scoped(scope, || wrapper(task.clone()))?;
            #[cfg(explicit)]
            {
                let target = &wrapper;
                Builder::new().spawn_scoped(scope, move || target(task))?;
            }
            #[cfg(not(any(borrow_task, explicit)))]
            Builder::new().spawn_scoped(scope, || wrapper(task))?;
            Ok(())
        })
    })
}

fn main() {
    let count = Mutex::new(0);
    run(|name| {
        *count.lock().unwrap() += name.len();
    })
    .unwrap();
    assert_eq!(*count.lock().unwrap(), 6);
}
