fn f(x: u8) -> u8 { match x { #![allow(unused)] #![cfg_attr(any(), deny(unused))] 0 => 1, _ => 2 } }
