mod graph { pub struct ActiveRun; }
macro_rules! import { ($p:path) => { use ::$p as T; }; }
import!(crate::graph::ActiveRun);
fn main() { let _: T = T; }
