use std::io::{self, BufWriter, Write};

use super::{Graph, ScopeFlags, Target};

impl Graph {
    pub(crate) fn write(&self, output: impl Write) -> io::Result<()> {
        let mut output = BufWriter::new(output);
        if let Some(expansion) = &self.expansion {
            expansion.write_files(self, &mut output)?;
        }
        for (id, name) in self.names.presented() {
            writeln!(output, "name {id} {name:?}")?;
        }
        for (id, module) in self.modules.records.iter().enumerate() {
            let Some(scope) = module.scope else {
                continue;
            };
            write!(
                output,
                "module {id} name={} file={} scope={scope} parent=",
                self.names.presented_index(module.name)?,
                module.file
            )?;
            match module.parent {
                Some(parent) => writeln!(output, "{parent}")?,
                None => writeln!(output, "root")?,
            }
        }
        for (id, scope) in self.scopes.iter().enumerate() {
            write!(
                output,
                "scope {id} module={} barrier={} parent=",
                scope.module,
                scope.flags.has(ScopeFlags::BARRIER)
            )?;
            match scope.parent {
                Some(parent) => writeln!(output, "{parent}")?,
                None => writeln!(output, "root")?,
            }
        }
        for (id, def) in self.definitions.iter().enumerate() {
            write!(
                output,
                "def {id} {} {} name={} scope={} access={}",
                def.namespace.label(),
                def.kind.label(),
                self.names.presented_index(def.name)?,
                def.scope,
                def.access
            )?;
            if let Some(site) = def.site {
                write!(output, " source={}:{}", site.file, site.node)?;
            }
            if let Some(scope) = def.members {
                write!(output, " members={scope}")?;
            }
            writeln!(output)?;
        }
        for (scope_id, scope) in self.scopes.iter().enumerate() {
            let mut entry = scope.first;
            while let Some(id) = entry {
                let slot = &self.slots[id.index()];
                entry = slot.next;
                let Some(binding) = slot.binding else {
                    continue;
                };
                let binding = if self.expansion.is_some()
                    && matches!(
                        self.def(binding.def).kind,
                        super::Kind::Local | super::Kind::Parameter | super::Kind::Label
                    ) {
                    let Some(&item) = self.shadowed_items.get(&slot.key) else {
                        continue;
                    };
                    item
                } else {
                    binding
                };
                write!(
                    output,
                    "binding scope={scope_id} {} name={} def={} ",
                    slot.key.namespace.label(),
                    self.names.presented_index(slot.key.name)?,
                    binding.def
                )?;
                match binding.origin {
                    super::Origin::Direct => write!(output, "Direct")?,
                    super::Origin::Import(id) => write!(output, "Import({id})")?,
                    super::Origin::Glob(id) => write!(output, "Glob({id})")?,
                }
                writeln!(
                    output,
                    " ambiguous={} access={}",
                    binding.ambiguous, binding.access
                )?;
            }
        }
        for reference in &self.references {
            let site = reference.site;
            write!(
                output,
                "ref {}:{} scope={} {} ",
                site.file,
                site.node,
                reference.scope,
                reference.namespace.label()
            )?;
            match reference.target {
                Target::Def(id) => writeln!(output, "def={id}")?,
                Target::Associated(id) => writeln!(output, "associated={id}")?,
                Target::SelfConstructor(id) => writeln!(output, "self-constructor={id}")?,
                Target::PendingExpansion(scope) => writeln!(output, "pending-expansion={scope}")?,
            }
        }
        for task in &self.expansions {
            writeln!(
                output,
                "expansion {}:{} scope={}",
                task.site.file, task.site.node, task.scope
            )?;
        }
        let modules = self.module_count();
        output.write_all(b"eof ")?;
        self.name_counts(&mut output, modules)?;
        if self.expansion.is_some() {
            output.write_all(b"end-expanded-crate ")?;
            self.summary(&mut output, modules)?;
        }
        output.flush()
    }

    fn module_count(&self) -> usize {
        self.modules
            .records
            .iter()
            .filter(|record| record.scope.is_some())
            .count()
    }

    pub(crate) fn write_counts(&self, output: impl Write) -> io::Result<()> {
        self.summary(output, self.module_count())
    }

    fn name_counts(&self, mut output: impl Write, modules: usize) -> io::Result<()> {
        writeln!(
            output,
            "files={} modules={} definitions={} references={}",
            self.modules.files.len(),
            modules,
            self.definitions.len(),
            self.references.len()
        )
    }

    fn summary(&self, mut output: impl Write, modules: usize) -> io::Result<()> {
        if let Some(expansion) = &self.expansion {
            writeln!(
                output,
                "files {} modules {} macros {} invocations {} captures {} definitions {} references {}",
                self.modules.files.len(),
                modules,
                expansion.macro_count(),
                expansion.invocation_count(),
                expansion.capture_count(),
                self.definitions.len(),
                self.references.len()
            )
        } else {
            self.name_counts(output, modules)
        }
    }
}
