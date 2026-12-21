macro_rules! remember {
    ($slot:ident) => {
        macro_rules! increase {
            () => {
                $slot += 2;
            };
        }
    };
}

fn read() -> (u8, u8) {
    let mut count = 3;
    remember!(count);
    let second = {
        let count = 10;
        increase!();
        count
    };
    (count, second)
}
