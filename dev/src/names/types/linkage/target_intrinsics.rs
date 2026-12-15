use std::collections::BTreeMap;
use std::io::{self, BufWriter, Write};

use super::{Graph, Library, Result, backend_intrinsic};

#[derive(Default)]
pub(crate) struct TargetIntrinsicCensus {
    declarations: BTreeMap<Box<str>, bool>,
}

impl TargetIntrinsicCensus {
    pub(crate) fn record(&mut self, graph: &Graph) -> Result<()> {
        let mut library = Library::discover(graph, false)?;
        for def in library.imports.into_keys() {
            let Some(name) = library.names.remove(&def) else {
                continue;
            };
            if name.starts_with("llvm.x86.") {
                let recognized = backend_intrinsic(&name).is_some();
                self.declarations.insert(name, recognized);
            }
        }
        Ok(())
    }

    pub(crate) fn write(self, output: impl Write) -> io::Result<()> {
        let mut out = BufWriter::new(output);
        writeln!(
            out,
            "rustgm-target-intrinsics\t1\tactive-x86-llvm-declarations\tanalysis-only"
        )?;
        let checked = self.declarations.len();
        let mut unsupported = 0;
        for (name, recognized) in self.declarations {
            let status = if recognized {
                "recognized"
            } else {
                unsupported += 1;
                "unsupported"
            };
            writeln!(out, "{status}\t{name}")?;
        }
        writeln!(
            out,
            "summary\tchecked\t{checked}\tunsupported\t{unsupported}"
        )?;
        out.flush()
    }
}
