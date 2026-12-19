// `take` receives the box itself. Calling it through `Box<dyn Speak>` moves
// the box into the concrete method, which drops it; the caller does not.
pub trait Speak{fn speak(&self)->u8;fn take(self:Box<Self>)->u8;}
impl Speak for Noisy{fn speak(&self)->u8{self.0}fn take(self:Box<Self>)->u8{(*self).speak()}}
#[unsafe(no_mangle)]pub extern "C" fn run()->u8{let b:Box<dyn Speak>=Box::new(Noisy(4));b.take()}
