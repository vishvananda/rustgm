mod table {
    macro_rules! declare {
        () => { pub struct Entry; };
    }
    macro_rules! visit {
        () => { let _entry = Entry; };
    }
    pub(crate) use declare;
    pub(crate) use visit;
}

macro_rules! invoke {
    ($caller:path) => { $caller! {} };
}

invoke!(table::declare);

fn main() {
    invoke!(table::visit);
}
