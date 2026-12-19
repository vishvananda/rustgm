// A default method takes `mut self: Box<Self>`, writes through the box and
// reads back before the box is dropped at its end.
pub trait Speak{fn speak(&self)->u8;fn reset(&mut self);fn take(mut self:Box<Self>)->u8{self.reset();self.speak()}}
impl Speak for Noisy{fn speak(&self)->u8{self.0}fn reset(&mut self){self.0=9}}
#[unsafe(no_mangle)]pub extern "C" fn run()->u8{let b:Box<dyn Speak>=Box::new(Noisy(4));b.take()}
