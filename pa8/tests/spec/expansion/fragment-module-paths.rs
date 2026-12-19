mod graph {
    macro_rules! restricted { ($p:path) => { pub(in $p) struct Inner; }; }
    macro_rules! typed { ($t:ty) => { pub(in $t) struct Typed; }; }
    pub mod deep { restricted!(crate::graph); typed!(crate::graph); }
    pub fn both() { let _ = (deep::Inner, deep::Typed); }
}
macro_rules! made { () => { struct Made; }; }
macro_rules! built { () => { struct Built; }; }
pub(crate) use built;
macro_rules! call { ($p:path) => { $p! {} }; }
call!(made);
call!(crate::built);
fn main() { let _ = graph::both(); let _ = Made; let _ = Built; }
