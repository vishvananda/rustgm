macro_rules! install {
    ($input:ident) => {
        macro_rules! pair {
            () => {{
                let item = 9;
                ($input, item)
            }};
        }
    };
}

fn read() -> (u8, u8) {
    let item = 4;
    install!(item);
    pair!()
}
