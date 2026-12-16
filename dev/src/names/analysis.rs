//! In-memory type checking for a single, self-contained crate.
use super::{
    Environment, ExpansionProvider, Graph, Input, Options, SourceOptions, SourceProvider, Warning,
    WarningCode, expand, types::TypedCrate,
};
use crate::source::Source;
use std::io::{self, Write};
use std::path::Path;

/// The expanded source graph and its checked types. All views use the same
/// type-checking result, including diagnostics emitted during analysis.
pub struct Analysis {
    graph: Graph,
    typed: TypedCrate,
    warnings: Vec<Warning>,
}

impl Analysis {
    /// Write the default edition's `--emit-types` listing.
    ///
    /// # Errors
    /// Returns the writer's error if the listing cannot be written.
    pub fn write_types(&self, output: impl Write) -> io::Result<()> {
        self.typed.write(&self.graph, false, output)
    }

    /// Write the corresponding `--count-types` summary.
    ///
    /// # Errors
    /// Returns the writer's error if the counts cannot be written.
    pub fn write_counts(&self, output: impl Write) -> io::Result<()> {
        self.typed.write_type_counts(&self.graph, false, output)
    }

    /// Lint codes and their rendered diagnostics, in emission order.
    pub fn warnings(&self) -> impl Iterator<Item = (WarningCode, String)> + '_ {
        self.warnings
            .iter()
            .map(|warning| (warning.code(), warning.to_string()))
    }
}

/// Analyze Rust 2024 source using the default bootstrap configuration.
/// The session has no auxiliary files, environment variables or macro hosts.
///
/// # Errors
/// Returns a diagnostic for invalid source or an unavailable external input.
pub fn analyze(source: &str) -> Result<Analysis, String> {
    let mut config = Options::default();
    config.enable_body_attributes();
    let input = Input {
        requested: "lib.rs".into(),
        canonical: None,
        source: Source::from_bytes(source.as_bytes().to_vec())
            .map_err(|error| error.to_string())?,
    };
    let options = SourceOptions {
        inspect_types: true,
        ..SourceOptions::default()
    };
    let mut graph = expand(input, &mut Isolated, &config, None, None, options)
        .map_err(|error| error.to_string())?;
    let mut warnings = Vec::new();
    let typed = graph
        .typecheck(&mut warnings)
        .map_err(|error| error.to_string())?;
    Ok(Analysis {
        graph,
        typed,
        warnings,
    })
}

struct Isolated;

impl SourceProvider for Isolated {
    fn canonical_path(&mut self, _: &Path) -> io::Result<Option<std::path::PathBuf>> {
        Ok(None)
    }

    fn read(&mut self, _: &Path) -> io::Result<Vec<u8>> {
        Err(io::ErrorKind::NotFound.into())
    }
}

impl ExpansionProvider for Isolated {
    fn read_resource(&mut self, path: &Path) -> io::Result<Vec<u8>> {
        self.read(path)
    }

    fn environment(&mut self, _: &str) -> Environment {
        Environment::Absent
    }
}
