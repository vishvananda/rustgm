macro_rules! empty { () => {} }
macro_rules! forward { ($($tokens:tt)*) => { $($tokens)* empty!{} } }

fn choose(first: bool) -> u8 {
    if first { 4 } else { 5 }
    empty!{}
    #[cfg(any())]
    { 6 }
}

fn main() {
    let value: u8 = {
        forward!{ forward!{ let n = choose(false); { n + 1 } } }
        empty!{}
        #[cfg(all())] empty!{}
    };
    let _ = 1 / ((value == 6) as u8);
}
