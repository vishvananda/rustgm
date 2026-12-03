fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}
/// A zero-sized field occupies no eightbyte, as `PhantomData` in `proc_macro`'s bridge closure.
struct Marker;
#[repr(C)]struct Value{head:u32,unit:(),tail:u32,marker:Marker}
#[unsafe(no_mangle)]pub extern "C" fn export_echo(x:Value)->Value{x}
#[unsafe(no_mangle)]pub extern "C" fn export_integer(a:u64,b:u64,c:u64,d:u64,e:u64,f:u64,x:Value,tail:f64)->Value{check(a+b+c+d+e+f==21&&tail==9.5);x}
#[unsafe(no_mangle)]pub extern "C" fn export_sse(a:f64,b:f64,c:f64,d:f64,e:f64,f:f64,g:f64,x:Value,tail:f64)->Value{check(a+b+c+d+e+f+g+tail==36.0);x}
unsafe extern "C"{safe fn host_echo(x:Value)->Value;safe fn host_callback(f:extern "C" fn(Value)->Value,x:Value)->Value;safe fn host_check()->u32;safe fn host_integer(a:u64,b:u64,c:u64,d:u64,e:u64,f:u64,x:Value,tail:f64)->Value;safe fn host_sse(a:f64,b:f64,c:f64,d:f64,e:f64,f:f64,g:f64,x:Value,tail:f64)->Value;}
fn value()->Value{Value{head:11,unit:(),tail:22,marker:Marker}}
fn same(r:Value)->bool{r.head==11&&r.tail==22}
fn main(){check(same(host_echo(value())));check(same(host_callback(export_echo,value())));check(same(host_integer(1,2,3,4,5,6,value(),9.5)));check(same(host_sse(1.0,2.0,3.0,4.0,5.0,6.0,7.0,value(),8.0)));check(host_check()==1);}
