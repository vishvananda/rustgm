#![feature(no_core,lang_items,intrinsics,rustc_attrs,const_trait_impl,const_destruct,unboxed_closures,extern_types,auto_traits)]
#![no_core]
#![allow(internal_features,dead_code,unused_variables)]
#![rustc_coherence_is_core]
#[lang="pointee_sized"]pub trait PointeeSized{}
#[lang="meta_sized"]pub trait MetaSized:PointeeSized{}
#[lang="sized"]pub trait Sized:MetaSized{}
#[lang="legacy_receiver"]pub trait LegacyReceiver:PointeeSized{}
impl<T:PointeeSized> LegacyReceiver for &T{}
impl<T:PointeeSized> LegacyReceiver for &mut T{}
#[lang="clone"]pub trait Clone:Sized{#[lang="clone_fn"]fn clone(&self)->Self;}
#[lang="copy"]pub trait Copy:Clone{}
impl Clone for u8{fn clone(&self)->Self{*self}}impl Copy for u8{}
impl<T:PointeeSized> Clone for &T{fn clone(&self)->Self{*self}}impl<T:PointeeSized> Copy for &T{}
#[lang="freeze"]pub unsafe auto trait Freeze{}
#[lang="destruct"]#[rustc_deny_explicit_impl]#[rustc_dyn_incompatible_trait]pub const trait Destruct:PointeeSized{}
#[lang="drop_glue"]pub const unsafe fn drop_glue<T:PointeeSized>(_:&mut T)where T:[const]Destruct{}
#[lang="tuple_trait"]#[rustc_deny_explicit_impl]pub trait Tuple{}
#[lang="fn_once"]pub const trait FnOnce<Args:Tuple>{#[lang="fn_once_output"]type Output;extern "rust-call" fn call_once(self,args:Args)->Self::Output;}
#[lang="fn_mut"]pub const trait FnMut<Args:Tuple>:FnOnce<Args>{extern "rust-call" fn call_mut(&mut self,args:Args)->Self::Output;}
#[lang="fn"]pub const trait Fn<Args:Tuple>:[const]FnMut<Args>{extern "rust-call" fn call(&self,args:Args)->Self::Output;}
#[rustc_intrinsic]pub const fn type_name<T:?Sized>()->&'static str;
/// As core's `any::type_name`, through an inline constant of a generic function.
pub const fn name_of<T:?Sized>()->&'static str{const{type_name::<T>()}}
/// As core's `any::type_name_of_val`, which names a closure or function item.
pub const fn name_of_val<T>(_:&T)->&'static str{name_of::<T>()}
pub fn plain(x:u8)->u8{x}
pub fn generic<T>(x:T)->T{x}
pub fn early<'a:'a>(x:&'a u8)->&'a u8{x}
pub struct Wrap<T>(pub T);
pub struct Holder<'a>(pub &'a u8);
pub struct Def<T,U=u16>(pub T,pub U);
pub enum Choice<T>{One(T),Neither}
pub struct S;
impl S{
    pub fn method(&self)->&'static str{let c=|x:u8|x;name_of_val(&c)}
    /// As proc_macro's `Client::expand1`: a closure over an `impl Fn` argument.
    pub const fn make(f:impl Fn(u8)->u8+Copy)->&'static str{let c=move|x:u8|f(x);name_of_val(&c)}
}
pub trait Tr{
    fn run(&self)->&'static str;
    fn provided(&self)->&'static str{let c=||0u8;name_of_val(&c)}
    fn assoc(){}
}
pub trait Gen<T=Self>{fn gen_run(&self)->&'static str;}
impl<T> Wrap<T>{
    pub fn get(&self)->&'static str{let c=||&self.0;name_of_val(&c)}
    pub fn item(){}
    pub fn both<U>(&self,u:U)->&'static str{let c=||0u8;name_of_val(&c)}
}
impl<T> Tr for Wrap<T>{fn run(&self)->&'static str{let c=||0u8;name_of_val(&c)}}
impl Gen for Wrap<u16>{fn gen_run(&self)->&'static str{let c=||0u8;name_of_val(&c)}}
impl Gen<u8> for Wrap<i8>{fn gen_run(&self)->&'static str{let c=||0u8;name_of_val(&c)}}
impl Tr for &S{fn run(&self)->&'static str{let c=||0u8;name_of_val(&c)}}
impl Tr for u32{fn run(&self)->&'static str{let c=||0u8;name_of_val(&c)}}
pub mod far{
    pub struct Far;
    impl crate::Tr for Far{fn run(&self)->&'static str{let c=||0u8;crate::name_of_val(&c)}}
    impl crate::Holder<'_>{pub fn far(&self)->&'static str{let c=||0u8;crate::name_of_val(&c)}}
    impl crate::Tr for crate::Holder<'_>{fn run(&self)->&'static str{let c=||0u8;crate::name_of_val(&c)}}
    pub mod deeper{pub fn konst<const N:usize>(){}}
}
pub mod num{impl u8{pub fn count(self)->u8{self}}}
unsafe extern "C"{pub fn abs(x:i32)->i32;pub type Opaque;}
pub fn closure_in<T>()->&'static str{let c=||0u8;name_of_val(&c)}
pub fn early_closure<'a:'a>(x:&'a u8)->&'static str{let c=||0u8;name_of_val(&c)}
pub fn nested()->&'static str{let outer=||{let inner=||0u8;name_of_val(&inner)};outer()}
pub fn local()->&'static str{struct Local;name_of::<Local>()}
pub fn local_helper()->&'static str{fn helper(){}name_of_val(&helper)}
pub fn local_constructor()->&'static str{struct Tuple(u8);name_of_val(&Tuple)}
pub fn local_method()->&'static str{struct Unit;impl Unit{fn f(){}}name_of_val(&Unit::f)}
#[unsafe(no_mangle)]pub static mut POINTERS:[&str;14]=[
    type_name::<fn(u8)->u8>(),
    type_name::<unsafe extern "C" fn(*const u8,...)->i32>(),
    type_name::<for<'a> fn(&'a u8)->&'a u8>(),
    type_name::<extern "C" fn()>(),
    type_name::<unsafe fn(u8)>(),
    type_name::<fn()->!>(),
    type_name::<fn((u8,u16),[u8;2])->()>(),
    type_name::<fn(&'static u8)>(),
    type_name::<for<'a> fn(Holder<'a>)>(),
    type_name::<fn(&mut u8)>(),
    type_name::<fn(fn(&u8))>(),
    type_name::<extern "C-unwind" fn()>(),
    type_name::<extern "rust-call" fn((u8,))>(),
    type_name::<Wrap<fn(u8)>>(),
];
#[unsafe(no_mangle)]pub static mut DEFAULTS:[&str;3]=[
    type_name::<Def<u8>>(),
    type_name::<Def<u8,u32>>(),
    type_name::<*const Opaque>(),
];
#[unsafe(no_mangle)]pub static mut CALLABLES:[&str;43]=[""; 43];
/// Every function item, constructor and closure name, from a function that runs.
#[unsafe(no_mangle)]pub extern "C" fn fill(){
    let byte=0u8;
    unsafe{CALLABLES=[
        name_of_val(&plain),
        name_of_val(&generic::<u8>),
        name_of_val(&early),
        name_of_val(&far::deeper::konst::<3>),
        name_of_val(&S::method),
        name_of_val(&Wrap::<u16>::item),
        name_of_val(&Wrap::<u8>::both::<u32>),
        name_of_val(&<Wrap<u8> as Tr>::assoc),
        name_of_val(&<Holder<'_> as Tr>::run),
        name_of_val(&<u8 as Clone>::clone),
        name_of_val(&u8::count),
        name_of_val(&Holder::far),
        name_of_val(&abs),
        name_of_val(&Choice::<u8>::One),
        name_of_val(&Wrap::<u8>),
        name_of_val(&Def::<u8>),
        name_of_val(&Holder),
        local(),
        local_helper(),
        local_constructor(),
        local_method(),
        S.method(),
        S::make(plain),
        S::make(far_plain),
        Wrap(1u8).get(),
        Wrap(1u8).both(2u16),
        Wrap(1u8).run(),
        Wrap(1u8).provided(),
        Wrap(1u16).gen_run(),
        Wrap(1i8).gen_run(),
        (&S).run(),
        1u32.run(),
        far::Far.run(),
        Holder(&byte).far(),
        Holder(&byte).run(),
        closure_in::<u16>(),
        early_closure(&byte),
        nested(),
        name_of_val(&||0u8),
        name_of::<fn(u8)>(),
        name_of::<Wrap<&u8>>(),
        name_of::<Choice<()>>(),
        name_of::<(Wrap<u8>,)>(),
    ];}
}
pub fn far_plain(x:u8)->u8{x}
