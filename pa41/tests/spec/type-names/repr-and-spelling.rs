#![deny(nonstandard_style)]

#[repr(C)]
struct c_record {
    value: u8,
}

#[repr(C)]
enum c_choice {
    First,
    #[allow(non_camel_case_types)]
    other_value,
}

struct X86_64;
struct _Foo_;
struct Étoile;
struct აბ;
