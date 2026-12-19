trait Compile {
    type Input;
    fn run(&self, input: Self::Input) -> u32;
}

struct Reader<'a> {
    count: &'a u32,
}

impl<'a> Compile for Reader<'a> {
    type Input = &'a u16;
    fn run(&self, input: Self::Input) -> u32 {
        *self.count + *input as u32
    }
}

fn apply<C: Compile>(reader: &mut C, input: C::Input) -> u32 {
    reader.run(input)
}

fn read(count: &u32, n: &u16) -> u32 {
    let mut reader: Reader<'static> = Reader { count: &17 };
    apply(&mut reader, n)
}

fn main() {
    let _ = 1 / ((read(&17, &25) == 42) as u32);
}
