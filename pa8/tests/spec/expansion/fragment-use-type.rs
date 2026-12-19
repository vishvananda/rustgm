mod graph { pub struct ActiveRun; }
macro_rules! import { ($t:ty) => { use $t as T; }; }
import!(&graph::ActiveRun);
fn main() {}
