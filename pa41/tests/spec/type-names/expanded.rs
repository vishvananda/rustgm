#![warn(non_camel_case_types)]

macro_rules! declare {
    ($name:ident) => {
        struct $name;
        struct from_definition;
    };
}
declare!(from_caller);
