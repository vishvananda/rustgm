trait K{const MIN:u8;}impl K for i32{const MIN:u8=7;}fn main(){let _:u8= <i32 as K>::MIN;}
