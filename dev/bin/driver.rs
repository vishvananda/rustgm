//! The command line of the compiler, shared by every binary that owns one.
use crate::{bringup, budget_options, crates, modules};
use rustgm::{
    expand::{self, config::Config},
    lex::{
        Lexer,
        render::{self, RenderError},
    },
    literal,
    support::source::SourceFile,
    syntax::expression,
};
use std::{
    fs,
    io::{self, Read, Write},
    process::ExitCode,
};

#[derive(Default)]
struct Options {
    input: Option<String>,
    output: Option<String>,
    count: bool,
    mode: String,
    config: Config,
    crates: crates::Options,
    /// Where the off-by-default trait query census writes its rows.
    query_census: Option<String>,
}

/// Consume an off-by-default observation mode. Neither changes any output:
/// `--self-check` repeats sealed tables' publication checks on every read,
/// and `--trait-query-census PATH` counts the queries a cache would answer.
fn observation(
    options: &mut Options,
    argument: &str,
    args: &mut impl Iterator<Item = String>,
) -> Result<bool, String> {
    match argument {
        "--self-check" => rustgm::support::sealed::request_self_check(),
        "--trait-query-census" => {
            if options.query_census.is_some() {
                return Err("duplicate --trait-query-census".into());
            }
            options.query_census = Some(args.next().ok_or("--trait-query-census requires a path")?);
            rustgm::sema::query_census::start();
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// A failed compilation still reports the queries it counted.
fn write_query_census(path: &str) -> Result<(), String> {
    use std::fmt::Write as _;
    let mut text = String::from(
        "rustgm-trait-query-census\t1\tshadow-count\tnot-a-qualification\n\
         phase\tlevel\tqueries\topen\tregional\tindependent\tindependent_keys\t\
         independent_first\tdependent\tdependent_keys\tdependent_first\t\
         structural_keys\tstructural_first\trenamed_keys\trenamed_first\n",
    );
    for (phase, level, row) in rustgm::sema::query_census::rows() {
        let _ = writeln!(
            text,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            phase.name(),
            level.name(),
            row.queries,
            row.open,
            row.regional,
            row.independent,
            row.independent_keys,
            row.independent_first,
            row.dependent,
            row.dependent_keys,
            row.dependent_first,
            row.structural_keys,
            row.structural_first,
            row.renamed_keys,
            row.renamed_first,
        );
    }
    for (event, count) in rustgm::sema::query_census::answer_rows() {
        let _ = writeln!(text, "answers\t{}\t{count}", event.name());
    }
    for (kind, count) in rustgm::sema::query_census::scope_rows() {
        let _ = writeln!(text, "scopes\t{kind}\t{count}");
    }
    fs::write(path, text).map_err(|error| format!("--trait-query-census {path}: {error}"))
}

fn selected_view(arg: &str) -> Option<(&str, bool)> {
    let (name, count) = arg
        .strip_prefix("--emit-")
        .map(|name| (name, false))
        .or_else(|| arg.strip_prefix("--count-").map(|name| (name, true)))?;
    matches!(
        name,
        "tokens"
            | "literals"
            | "token-trees"
            | "ast"
            | "crate-ast"
            | "names"
            | "expanded"
            | "expanded-crate"
            | "types"
            | "semantics"
            | "trait-semantics"
            | "generic-semantics"
            | "patterns"
            | "layouts"
            | "body-ir"
            | "ownership"
            | "regions"
            | "loans"
            | "constants"
            | "lowir"
    )
    .then_some((name, count))
}

fn options(mut args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut options = Options::default();
    let mut budgets = budget_options::Options::default();
    while let Some(arg) = args.next() {
        if budgets.consume(&arg, &mut args, &mut options.config)?
            || bringup::consume(&arg, &mut args)?
            || observation(&mut options, &arg, &mut args)?
        {
            continue;
        }
        if let Some((name, count)) = selected_view(&arg) {
            options.mode = format!("--emit-{name}");
            options.count = count;
            continue;
        }
        if let Some(value) = arg.strip_prefix("--cap-lints=") {
            options
                .config
                .set_lint_cap(rustgm::support::diagnostics::LintCap::parse(value)?);
            continue;
        }
        if options.crates.consume(&arg, &mut args)? {
            continue;
        }
        match arg.as_str() {
            "--cap-lints" => {
                let value = args.next().ok_or("--cap-lints requires a level")?;
                options
                    .config
                    .set_lint_cap(rustgm::support::diagnostics::LintCap::parse(&value)?);
            }
            "--cfg" => {
                let setting = args.next().ok_or("--cfg requires an option")?;
                options
                    .config
                    .add(&setting)
                    .map_err(|e| format!("--cfg: {}: {}", e.offset, e.message))?;
            }
            "--edition=2015" | "--edition=2018" | "--edition=2021" | "--edition=2024" => {
                use rustgm::support::edition::Edition;
                options.config.set_edition(match arg.as_str() {
                    "--edition=2015" => Edition::Rust2015,
                    "--edition=2018" => Edition::Rust2018,
                    "--edition=2021" => Edition::Rust2021,
                    _ => Edition::Rust2024,
                });
            }
            "--ub-checks=yes" | "--ub-checks=no" => {
                options.config.set_runtime_checks(
                    rustgm::support::runtime_checks::RuntimeCheckConfig::with_ub_checks(
                        arg == "--ub-checks=yes",
                    ),
                );
            }
            "--panic=abort" | "--panic=unwind" => {
                use rustgm::support::runtime_checks::PanicStrategy;
                options
                    .config
                    .set_panic_strategy(if arg == "--panic=abort" {
                        PanicStrategy::Abort
                    } else {
                        PanicStrategy::Unwind
                    });
            }
            "-o" => options.output = Some(args.next().ok_or("-o requires a path")?),
            "-" => options.input = Some(arg),
            _ if arg.starts_with('-') => return Err(format!("unknown option: {arg}")),
            _ if options.input.is_none() => options.input = Some(arg),
            _ => return Err("expected one source file".into()),
        }
    }
    if options.mode.is_empty() {
        return Err("usage: rustgm --emit-tokens|--emit-literals [-o OUTPUT] [SOURCE|-]".into());
    }
    options
        .crates
        .validate(&options.mode, options.count, options.output.as_deref())?;
    bringup::validate(&options.crates)?;
    options.crates.configure_guests(&mut options.config)?;
    Ok(options)
}

fn compile(options: &Options) -> Result<(), String> {
    let mut bytes = Vec::new();
    if let Some(path) = options.input.as_deref().filter(|path| *path != "-") {
        bytes = fs::read(path).map_err(|e| e.to_string())?;
    } else {
        io::stdin()
            .lock()
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
    }
    let source = SourceFile::new(bytes)?;
    let stdout = io::stdout();
    let mut output: Box<dyn Write> = match &options.output {
        Some(path) => Box::new(io::BufWriter::new(
            fs::File::create(path).map_err(|e| e.to_string())?,
        )),
        None => Box::new(io::BufWriter::new(stdout.lock())),
    };
    let result = if matches!(
        options.mode.as_str(),
        "--emit-names"
            | "--emit-expanded-crate"
            | "--emit-types"
            | "--emit-semantics"
            | "--emit-trait-semantics"
            | "--emit-generic-semantics"
            | "--emit-patterns"
            | "--emit-layouts"
            | "--emit-body-ir"
            | "--emit-ownership"
            | "--emit-regions"
            | "--emit-loans"
            | "--emit-constants"
            | "--emit-lowir"
    ) {
        modules::run(
            source,
            options.input.as_deref(),
            &options.config,
            &options.crates,
            options.count,
            if options.mode == "--emit-names" {
                modules::Mode::Names
            } else if options.mode == "--emit-patterns" {
                modules::Mode::Patterns
            } else if options.mode == "--emit-semantics" {
                modules::Mode::Semantics
            } else if options.mode == "--emit-trait-semantics" {
                modules::Mode::Relationships
            } else if options.mode == "--emit-generic-semantics" {
                modules::Mode::Generics
            } else if options.mode == "--emit-types" {
                modules::Mode::Types
            } else if options.mode == "--emit-layouts" {
                modules::Mode::Layouts
            } else if options.mode == "--emit-body-ir" {
                modules::Mode::Bodies
            } else if options.mode == "--emit-ownership" {
                modules::Mode::Ownership
            } else if options.mode == "--emit-regions" {
                modules::Mode::Regions
            } else if options.mode == "--emit-loans" {
                modules::Mode::Loans
            } else if options.mode == "--emit-constants" {
                modules::Mode::Constants
            } else if options.mode == "--emit-lowir" {
                modules::Mode::Lowir
            } else {
                modules::Mode::Expanded
            },
            &mut output,
        )
    } else if options.count {
        count(options, source.text(), &mut output)
    } else {
        render_view(options, source.text(), &mut output)
    };
    output.flush().map_err(|e| e.to_string())?;
    result
}

fn count(options: &Options, source: &str, output: &mut impl Write) -> Result<(), String> {
    if options.mode == "--emit-expanded" {
        let report = expand::macros::session::analyze(source, &options.config)
            .map_err(|e| format!("{}: {}", e.offset, e.message))?;
        let captures: usize = report
            .invocations
            .iter()
            .map(|i| i.matched.captures.values.len())
            .sum();
        let pieces: usize = report
            .invocations
            .iter()
            .map(|i| i.transcription.pieces.len())
            .sum();
        writeln!(
            output,
            "definitions {} invocations {} captures {captures} pieces {pieces} bytes {}",
            report.definitions.len(),
            report.invocations.len(),
            source.len()
        )
        .map_err(|e| e.to_string())
    } else if options.mode == "--emit-crate-ast" {
        let report = expand::crate_syntax::analyze(source, &options.config)
            .map_err(|e| format!("{}: {}", e.offset, e.message))?;
        writeln!(
            output,
            "nodes {} items {} active {} attributes {} lookahead {} bytes {}",
            report.ast.nodes.len(),
            report.ast.items.len(),
            report.active.iter().filter(|active| **active).count(),
            report.ast.attributes.len(),
            report.ast.lookahead_high_water,
            source.len()
        )
        .map_err(|e| e.to_string())
    } else if options.mode == "--emit-ast" {
        let ast = expression::parse(source).map_err(|e| format!("{}: {}", e.offset, e.message))?;
        writeln!(
            output,
            "nodes {} edges {} captures {} lookahead {} bytes {}",
            ast.nodes.len(),
            ast.edges.len(),
            ast.captures.len(),
            ast.lookahead_high_water,
            source.len()
        )
        .map_err(|e| e.to_string())
    } else if options.mode == "--emit-token-trees" {
        let report = expand::render::analyze(source, &options.config)
            .map_err(|e| format!("{}: {}", e.offset, e.message))?;
        writeln!(
            output,
            "trees {} attributes {} bytes {}",
            report.forest.nodes().len(),
            report.attributes.entries.len(),
            source.len()
        )
        .map_err(|e| e.to_string())
    } else if options.mode == "--emit-literals" {
        let count =
            literal::render::count(source).map_err(|e| format!("{}: {}", e.offset, e.message))?;
        writeln!(output, "literals {count} bytes {}", source.len()).map_err(|e| e.to_string())
    } else {
        let mut lexer = Lexer::new(source).map_err(|e| e.message.to_owned())?;
        let mut count = 0_u64;
        while lexer
            .next_token()
            .map_err(|e| format!("{}: {}", e.offset, e.message))?
            .is_some()
        {
            count += 1;
        }
        writeln!(output, "tokens {count} bytes {}", source.len()).map_err(|e| e.to_string())
    }
}

fn render_view(options: &Options, source: &str, output: &mut impl Write) -> Result<(), String> {
    let rendered = if options.mode == "--emit-expanded" {
        expand::macros::render::expanded(source, &options.config, output)
    } else if options.mode == "--emit-crate-ast" {
        expand::crate_syntax::render(source, &options.config, output)
    } else if options.mode == "--emit-ast" {
        expression::render::expression(source, output)
    } else if options.mode == "--emit-token-trees" {
        expand::render::token_trees(source, &options.config, output)
    } else if options.mode == "--emit-literals" {
        literal::render::literals(source, output)
    } else {
        render::tokens(source, output)
    };
    rendered.map_err(|error| match error {
        RenderError::Lex(error) => format!("{}: {}", error.offset, error.message),
        RenderError::Io(error) => error.to_string(),
    })
}

/// Compile as the arguments after the program name direct.
pub fn run(arguments: impl Iterator<Item = String>) -> ExitCode {
    match options(arguments) {
        Ok(options) => {
            let compiled = compile(&options);
            let _ = bringup::waivers();
            let compiled = match options.query_census.as_deref().map(write_query_census) {
                Some(Err(error)) => compiled.and(Err(error)),
                _ => compiled,
            };
            match compiled {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    let _ = writeln!(io::stderr().lock(), "ERROR: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Err(error) => {
            let _ = writeln!(io::stderr().lock(), "USAGE: {error}");
            ExitCode::from(2)
        }
    }
}
