pub trait Tr<'a> {
    type Assoc;
}

pub struct S<'a, T: Tr<'a>> {
    a: Option<u32>,
    f: Option<T::Assoc>,
    m: std::sync::Mutex<Vec<T::Assoc>>,
    _p: &'a (),
}

fn req_send<X: Send>(x: X) -> X { x }

impl<'a, T: Tr<'a>> S<'a, T>
where
    T::Assoc: Sync + Send,
{
    pub fn check_both(&self) -> (bool, bool) {
        let c1 = req_send(|| self.f.is_some());
        let c2 = req_send(|| self.a.is_some() && self.m.lock().unwrap().is_empty());
        (c1(), c2())
    }
}

#[cfg(missing_sync)]
impl<'a, T: Tr<'a>> S<'a, T> {
    pub fn bad(&self) {
        let c = || self.f.is_some();
        let _ = req_send(c);
    }
}

struct Impl;
impl<'a> Tr<'a> for Impl {
    type Assoc = u32;
}

fn main() {
    let s = S::<'_, Impl> {
        a: Some(1),
        f: Some(2),
        m: std::sync::Mutex::new(Vec::new()),
        _p: &(),
    };
    let (x, y) = s.check_both();
    println!("{} {}", x, y);
}
