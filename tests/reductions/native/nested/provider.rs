pub struct Guard;
impl Drop for Guard { fn drop(&mut self) {} }

pub fn nested<T: Copy>(value: T) -> T {
    let outer = || move || value;
    outer()()
}
