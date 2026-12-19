mod graph {
    pub struct ActiveRun;
    pub struct Idle;
    pub mod deep { pub struct Leaf; }
    pub mod wide { pub struct Open; }
}
macro_rules! alias { ($p:path) => { use $p as Run; }; }
macro_rules! plain { ($p:path) => { use $p; }; }
macro_rules! group { ($p:path) => { use $p::{self as g, Idle as Rest}; }; }
macro_rules! glob { ($t:ty) => { use $t::*; }; }
macro_rules! export { ($p:path) => { pub use $p as Exported; }; }
macro_rules! forward { ($p:path) => { export!($p); }; }
macro_rules! local { ($p:path) => {{ use $p as T; let _: T = graph::ActiveRun; }}; }
alias!(graph::ActiveRun);
plain!(crate::graph::deep::Leaf);
group!(graph);
glob!(graph::wide);
forward!(self::graph::Idle);
fn main() {
    let _: Run = g::ActiveRun;
    let _: Leaf = Leaf;
    let _: Rest = Exported;
    let _: Open = Open;
    local!(graph::ActiveRun);
}
