mod graph { pub struct ActiveRun; }
macro_rules! import { ($p:path) => { use $p::ActiveRun; }; }
import!(graph);
fn main() { let _: ActiveRun = ActiveRun; }
