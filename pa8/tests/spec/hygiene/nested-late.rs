macro_rules! install {
    ($name:ident) => {
        macro_rules! read {
            () => { $name };
        }
    };
}

fn read_value() -> u8 {
    install!(item);
    let item = 3;
    read!()
}
