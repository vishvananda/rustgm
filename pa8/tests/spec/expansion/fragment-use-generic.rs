mod graph { pub struct Run<T>(pub T); }
macro_rules! import { ($p:path) => { use $p as R; }; }
import!(graph::Run<u8>);
fn main() { let _: R<u8> = R(1); }
