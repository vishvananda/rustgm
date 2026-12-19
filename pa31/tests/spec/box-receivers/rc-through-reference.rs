// `get` takes `Rc<Self>`. A `&dyn Speak` holds no `Rc`, so it has no such
// method (E0599).
pub trait Speak{fn get(self:Rc<Self>)->u8;}
impl Speak for Noisy{fn get(self:Rc<Self>)->u8{(*self).0}}
fn call(x:&dyn Speak)->u8{x.get()}
#[unsafe(no_mangle)]pub extern "C" fn run()->u8{call(&Noisy(4))}
