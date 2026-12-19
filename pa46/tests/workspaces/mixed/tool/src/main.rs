use facade::Describe;

#[derive(Describe)]
struct Gadget;

#[derive(Describe)]
enum Mode {
    _On,
}

fn main() {
    println!("tool {} is {}", tool::version(), tool::volume());
    println!("{}", Gadget::describe());
    println!("{}", Mode::describe());
    println!("crate {} binary {}", module_path!(), env!("CARGO_BIN_NAME"));
}
