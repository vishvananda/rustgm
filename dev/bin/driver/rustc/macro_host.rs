//! A procedural-macro unit's host, built as the course builds one
//! (`scripts/proc_macro_host.py`, PA38 and PA39) but in this process. The
//! interface comes from the crate's root, as the interface session reads
//! it, together with the generated harness; a root that invokes an item
//! macro is read expanded over the host's graph. The host links the macro
//! crate and generated harness with the installed server and its std graph.
use super::Error;
use super::codegen::Panic;
use super::command::Command;
use super::link::{self, Image, with_suffix};
use super::query;
use super::recipe::{Closure, MacroHost, Recipe};
use super::session::{Added, Plan, Unit};
use super::sysroot::Sysroot;
use crate::driver::source_graph::Built;
use crate::driver::{Failure, SourceFiles, procedural, read_input};

/// Build the host of the macro crate `unit.recipe` beside `image.output`,
/// the `.so` Cargo expects.
pub(super) fn build(
    command: &Command,
    files: &dyn SourceFiles,
    sysroot: &Sysroot,
    closure: &Closure,
    unit: Unit<'_>,
    image: Image<'_>,
) -> Result<(MacroHost, Built), Error> {
    let recipe: &Recipe = unit.recipe;
    let output = image.output;
    let host = MacroHost {
        interface: with_suffix(output, ".interface"),
        executable: with_suffix(output, ".host"),
    };
    let harness = with_suffix(output, ".harness.rs");
    let options = procedural::Options {
        crate_name: Some(recipe.crate_name.clone()),
        identity: Some(recipe.unit.clone()),
        interface_output: Some(host.interface.clone()),
        harness_output: Some(harness.clone()),
        ..procedural::Options::default()
    };
    let input =
        read_input(files, Some(recipe.root.as_os_str()), recipe.edition).map_err(Error::Compile)?;
    // A macro host always unwinds, whatever the unit's panic strategy, as
    // the original `proc_macro` bridge catches a macro's panic.
    let hosted = sysroot.hosted(Panic::Unwind, false)?;
    let plan = |hosted, unit, added, arguments| Plan {
        hosted,
        closure,
        unit,
        added,
        library: false,
        arguments,
    };
    // The interface expands the final guest under its own proc_macro
    // profile. Only the host session adds the server and harness, marks
    // the preceding library as the macro crate and writes dep-info.
    let interface_unit = Unit {
        recipe,
        profile: unit.profile.clone(),
        dep_info: None,
        warnings: unit.warnings.clone(),
    };
    let mut planning = None;
    let written = procedural::write_interface(
        &input,
        &query::configuration(command)?,
        &recipe.crate_name,
        &options,
        || match plan(hosted, interface_unit, Vec::new(), Vec::new()).invocation(image.level) {
            Ok((invocation, _)) => invocation.expand_source_graph(files),
            Err(error) => {
                planning = Some(error);
                Err(Failure::Usage("procedural macro interface session"))
            }
        },
    );
    if let Some(error) = planning {
        return Err(error);
    }
    written.map_err(Error::Compile)?;
    let (invocation, _) = plan(
        sysroot.macro_host()?,
        unit,
        vec![Added {
            key: "app",
            root: harness.clone(),
        }],
        vec![
            "--proc-macro-crate".into(),
            recipe.crate_name.clone().into(),
        ],
    )
    .invocation(image.level)?;
    let built = link::program(
        &invocation,
        files,
        sysroot,
        Image {
            output: &host.executable,
            ..image
        },
    )?;
    let _ = std::fs::remove_file(&harness);
    Ok((host, built))
}
