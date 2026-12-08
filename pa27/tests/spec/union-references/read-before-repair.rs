union Flag {
    bits: u32,
    flag: bool,
}

const FLAG: bool = {
    let mut flag = Flag { bits: 2 };
    unsafe {
        let field = &mut flag.flag;
        *field = !*field;
        flag.flag
    }
};

fn main() {
    let _ = FLAG;
}
