// Method syntax steps through a pinned box to an inherent or trait method
// whose receiver is `Pin<Box<Self>>`. Each call consumes and drops its box.
pub trait Speak{fn take(self:Pin<Box<Self>>)->u8;}
impl Speak for Noisy{fn take(self:Pin<Box<Self>>)->u8{(*self.pointer).0}}
impl Noisy{fn peek(self:Pin<Box<Self>>)->u8{(*self.pointer).0}}
#[unsafe(no_mangle)]pub extern "C" fn run()->u8{
    let first:Pin<Box<Noisy>>=Pin{pointer:Box::new(Noisy(2))};
    let second:Pin<Box<Noisy>>=Pin{pointer:Box::new(Noisy(first.peek()))};
    second.take()
}
