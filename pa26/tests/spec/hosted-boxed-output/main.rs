trait Describe {
    fn value(&self) -> u8;
}
struct Report(u8);
impl Describe for Report {
    fn value(&self) -> u8 {
        self.0
    }
}

impl From<Report> for Box<dyn Describe + Send + Sync + 'static> {
    fn from(input: Report) -> Self {
        Box::new(input)
    }
}

impl From<Report> for Box<dyn Describe + 'static> {
    fn from(input: Report) -> Self {
        Box::<dyn Describe + Send + Sync>::from(input)
    }
}

fn main() {
    let output = Box::<dyn Describe>::from(Report(17));
    assert_eq!(output.value(), 17);
}
