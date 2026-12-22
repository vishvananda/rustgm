fn overwrite(value: &mut u8) {
    let observe = || {
        let _: &u8 = value;
    };
    *value = 2;
    observe();
}

fn main() {
    overwrite(&mut 1);
}
