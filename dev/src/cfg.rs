use crate::fasthash::{HashMap, HashSet};
use std::borrow::Cow;
use std::ffi::OsString;

use crate::edition::Edition;
use crate::identifier;
use crate::lexer::{Kind, Lexed, Lexer};
use crate::literal::{self, Literal, StringKind};
use crate::source::Relocation;
use crate::source::{Diagnostic, Offset, Source, Span};
use crate::token_tree::{Delimiter, Siblings, TreeKind};

const MAX_PREDICATE_DEPTH: usize = 128;
pub(crate) const ATOMIC_GATE: &str = "cfg(target_has_atomic_load_store) requires cfg_target_has_atomic or its actual macro allowance";

#[derive(Clone, Copy)]
pub(crate) struct ExpansionFacts<'a> {
    pub(crate) atomic: bool,
    pub(crate) allowance: Option<&'a dyn Fn(Offset) -> bool>,
    pub(crate) captured: Option<&'a dyn CfgCaptures>,
}

pub(crate) trait CfgCaptures {
    fn cfg_element(&self, token: Lexed) -> Option<CapturedCfg<'_>>;
}

pub(crate) enum CapturedCfg<'a> {
    Literal(Lexed),
    Meta { path: Span, args: MetaArgs<'a> },
}

pub(crate) enum MetaArgs<'a> {
    Word,
    Value(Option<Lexed>),
    Group(Siblings<'a>, Relocation),
}

type DocumentationGate<'a> = &'a dyn Fn(&str, Offset) -> bool;

#[derive(Clone, Copy)]
struct View<'a> {
    source: &'a Source,
    location: Option<Relocation>,
    expansion: Option<ExpansionFacts<'a>>,
    documentation_gate: Option<DocumentationGate<'a>>,
}

impl View<'_> {
    fn offset(self, offset: Offset) -> Offset {
        self.location.map_or(offset, |map| map.offset(offset))
    }

    fn span(self, span: Span) -> Span {
        self.location.map_or(span, |map| map.span(span))
    }

    fn lexed(self, mut token: Lexed) -> Lexed {
        token.token.span = self.span(token.token.span);
        if token.token.kind != Kind::OpaqueFragment {
            token.suffix_start = self.offset(token.suffix_start);
        }
        token
    }

    fn eat(self, input: &mut Siblings<'_>, spelling: &str) -> bool {
        if input.peek().is_some_and(|(_, token)| {
            matches!(token.kind, TreeKind::Leaf(Kind::Punctuation))
                && self.source.spelling(self.span(token.span)) == spelling
        }) {
            input.next();
            true
        } else {
            false
        }
    }
}

#[derive(Clone, Default)]
pub(crate) struct ParseOptions {
    body_attributes: bool,
    pub(crate) expansion_view: bool,
    pub(crate) procedural_items: bool,
}

#[derive(Clone, Default)]
pub(crate) struct Options {
    custom: HashMap<Box<str>, CustomOption>,
    test: Test,
    pub(crate) parsing: ParseOptions,
    pub(crate) overflow_checks: bool,
    pub(crate) unwind: bool,
    pub(crate) build: BuildCfgs,
}

/// `cfg(test)`, and whether rustc's `--test` also gives the crate a
/// generated harness `main`.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Test {
    #[default]
    Off,
    Cfg,
    Harness,
}

/// The cfgs that rustc's `-C debug-assertions` and the `proc-macro` crate
/// type set. The course profile keeps both off.
#[derive(Clone, Copy, Default)]
pub(crate) struct BuildCfgs {
    pub(crate) debug_assertions: bool,
    pub(crate) proc_macro: bool,
}

#[derive(Clone, Default)]
struct CustomOption {
    flag: bool,
    values: HashSet<Box<[u8]>>,
}

impl Options {
    pub(crate) fn expansion_view() -> Self {
        Self {
            parsing: ParseOptions {
                expansion_view: true,
                ..ParseOptions::default()
            },
            ..Self::default()
        }
    }

    pub(crate) fn enable_body_attributes(&mut self) {
        self.parsing.body_attributes = true;
    }

    pub(crate) fn body_attributes(&self) -> bool {
        self.parsing.body_attributes
    }

    pub(crate) fn test_enabled(&self) -> bool {
        self.test != Test::Off
    }

    /// rustc's `--test`: `cfg(test)` and a generated harness.
    pub(crate) fn enable_test_harness(&mut self) {
        self.test = Test::Harness;
    }

    pub(crate) fn test_harness(&self) -> bool {
        self.test == Test::Harness
    }

    pub(crate) fn define(
        &mut self,
        argument: OsString,
        edition: Edition,
    ) -> Result<(), &'static str> {
        self.define_inner(argument, edition, false)
    }

    pub(crate) fn define_expansion(
        &mut self,
        argument: OsString,
        edition: Edition,
    ) -> Result<(), &'static str> {
        self.define_inner(argument, edition, true)
    }

    fn define_inner(
        &mut self,
        argument: OsString,
        edition: Edition,
        allow_test: bool,
    ) -> Result<(), &'static str> {
        const INVALID: &str = "expected --cfg flag or --cfg 'key=\"value\"'";

        let source = Source::from_bytes_in(argument.into_encoded_bytes(), edition)
            .map_err(|_| "invalid --cfg text")?;
        let mut lexer = Lexer::fragment(&source);
        let name = lexer
            .next_significant()
            .map_err(|e| e.message)?
            .ok_or(INVALID)?
            .token;
        let name =
            identifier::name_in(name.kind, source.spelling(name.span), edition).ok_or(INVALID)?;
        if allow_test
            && name == "test"
            && lexer.next_significant().map_err(|e| e.message)?.is_none()
        {
            if self.test == Test::Off {
                self.test = Test::Cfg;
            }
            return Ok(());
        }
        if controlled(name) {
            return Err("cannot override compiler-controlled cfg option");
        }
        let mut next = || lexer.next_significant().map_err(|e| e.message);
        let value = if let Some(equals) = next()? {
            if equals.token.kind != Kind::Punctuation || source.spelling(equals.token.span) != "=" {
                return Err(INVALID);
            }
            let value = cfg_string(&source, next()?, source.len()).map_err(|e| e.message)?;
            if next()?.is_some() {
                return Err(INVALID);
            }
            Some(value)
        } else {
            None
        };

        let option = self.custom.entry(name.into()).or_default();
        if let Some(value) = value {
            option.values.insert(value.into_owned().into_boxed_slice());
        } else {
            option.flag = true;
        }
        Ok(())
    }

    fn has(&self, name: &str, value: Option<&[u8]>) -> bool {
        if name == "test" {
            return value.is_none() && self.test_enabled();
        }
        if name == "overflow_checks" {
            return value.is_none() && self.overflow_checks;
        }
        if name == "debug_assertions" {
            return value.is_none() && self.build.debug_assertions;
        }
        if name == "proc_macro" {
            return value.is_none() && self.build.proc_macro;
        }
        if name == "panic" {
            let strategy: &[u8] = if self.unwind { b"unwind" } else { b"abort" };
            return value == Some(strategy);
        }
        if controlled(name) {
            return fixed_option(name, value);
        }
        self.custom.get(name).is_some_and(|option| match value {
            Some(value) => option.values.contains(value),
            None => option.flag,
        })
    }

    // Reads one member of a cfg predicate list and its optional trailing comma.
    pub(crate) fn expanded_argument(
        &self,
        source: &Source,
        siblings: &mut Siblings<'_>,
        end: Offset,
        expansion: Option<ExpansionFacts<'_>>,
    ) -> Result<(bool, bool), Diagnostic> {
        self.read_argument(
            View {
                source,
                location: None,
                expansion,
                documentation_gate: None,
            },
            siblings,
            end,
            0,
        )
    }

    pub(crate) fn documentation_predicate(
        &self,
        source: &Source,
        terms: &mut Siblings<'_>,
        end: Offset,
        allowed: DocumentationGate<'_>,
    ) -> Result<(), Diagnostic> {
        let offset = terms.offset(end);
        self.read_argument(
            View {
                source,
                location: None,
                expansion: None,
                documentation_gate: Some(allowed),
            },
            terms,
            end,
            0,
        )?;
        if terms.peek().is_some() {
            return Err(Diagnostic {
                offset,
                message: "expected cfg predicate arguments",
            });
        }
        Ok(())
    }

    pub(crate) fn select_predicate(
        &self,
        source: &Source,
        terms: &mut Siblings<'_>,
        end: Offset,
        facts: ExpansionFacts<'_>,
    ) -> Result<bool, Diagnostic> {
        if terms.eat(source, Kind::Identifier, "_") {
            return Ok(true);
        }
        self.predicate(
            View {
                source,
                location: None,
                expansion: Some(facts),
                documentation_gate: None,
            },
            terms,
            end,
            0,
        )
    }

    fn read_argument(
        &self,
        view: View<'_>,
        siblings: &mut Siblings<'_>,
        end: Offset,
        depth: usize,
    ) -> Result<(bool, bool), Diagnostic> {
        let offset = siblings
            .peek()
            .map_or(end, |(_, tree)| view.offset(tree.span.start));
        let value = self.predicate(view, siblings, end, depth)?;
        let comma = view.eat(siblings, ",");
        if !comma && siblings.peek().is_some() {
            return Err(Diagnostic {
                offset,
                message: "expected cfg predicate arguments",
            });
        }
        Ok((value, comma))
    }

    fn predicate(
        &self,
        view: View<'_>,
        siblings: &mut Siblings<'_>,
        end: Offset,
        depth: usize,
    ) -> Result<bool, Diagnostic> {
        let expected = |offset| Diagnostic {
            offset,
            message: "expected cfg predicate",
        };
        let (_, tree) = siblings.next().ok_or_else(|| expected(end))?;
        let span = view.span(tree.span);
        let start = span.start;
        let TreeKind::Leaf(kind) = tree.kind else {
            return Err(expected(start));
        };
        if kind == Kind::OpaqueFragment {
            let token = view.lexed(tree.lexed().ok_or_else(|| expected(start))?);
            let captured = view
                .expansion
                .and_then(|facts| facts.captured)
                .and_then(|store| store.cfg_element(token));
            if let Some(CapturedCfg::Literal(literal)) = captured {
                return match view.source.spelling(literal.token.span) {
                    "true" => Ok(true),
                    "false" => Ok(false),
                    _ => Err(expected(start)),
                };
            }
            if let Some(CapturedCfg::Meta { path, args }) = captured {
                let name = view.source.spelling(path);
                return match args {
                    MetaArgs::Word => self.test_cfg(view, name, start, None),
                    MetaArgs::Value(token) => {
                        let value = cfg_captured_string(view.source, token, start)?;
                        self.test_cfg(view, name, start, Some(&value))
                    }
                    MetaArgs::Group(mut args, map) => self.compound(
                        View {
                            location: Some(map),
                            ..view
                        },
                        &mut args,
                        name,
                        start,
                        end,
                        depth,
                    ),
                };
            }
            return Err(expected(start));
        }
        let spelling = view.source.spelling(span);
        if kind == Kind::Identifier {
            match spelling {
                "true" => return Ok(true),
                "false" => return Ok(false),
                _ => {}
            }
        }
        let name = identifier::name_in(kind, spelling, view.source.token_edition(span.start))
            .ok_or_else(|| {
                if view.documentation_gate.is_some() {
                    Diagnostic {
                        offset: start,
                        message: "expected cfg predicate name",
                    }
                } else {
                    expected(start)
                }
            })?;
        if let Some((id, group)) = siblings.peek()
            && matches!(group.kind, TreeKind::Group(Delimiter::Paren))
        {
            siblings.next();
            let mut args = siblings.children(id);
            return self.compound(view, &mut args, name, start, end, depth);
        }
        if view.eat(siblings, "=") {
            let offset = siblings
                .peek()
                .map_or(end, |(_, tree)| view.offset(tree.span.start));
            let token = siblings
                .next()
                .and_then(|(_, tree)| tree.lexed())
                .map(|token| view.lexed(token));
            let value = if let Some(token) =
                token.filter(|token| token.token.kind == Kind::OpaqueFragment)
            {
                let parser = view.expansion.and_then(|facts| facts.captured);
                let literal = match parser.and_then(|captures| captures.cfg_element(token)) {
                    Some(CapturedCfg::Literal(literal)) => Some(literal),
                    _ => None,
                };
                cfg_captured_string(view.source, literal, offset)?
            } else {
                cfg_string(view.source, token, offset)?
            };
            self.test_cfg(view, name, start, Some(&value))
        } else {
            self.test_cfg(view, name, start, None)
        }
    }

    fn test_cfg(
        &self,
        view: View<'_>,
        name: &str,
        offset: Offset,
        value: Option<&[u8]>,
    ) -> Result<bool, Diagnostic> {
        if let Some(allowed) = view.documentation_gate {
            let gate = match name {
                "sanitize" => Some("cfg_sanitize"),
                "target_has_atomic_load_store" | "target_has_atomic_equal_alignment" => {
                    Some("cfg_target_has_atomic")
                }
                "target_has_reliable_f16"
                | "target_has_reliable_f16_math"
                | "target_has_reliable_f128"
                | "target_has_reliable_f128_math" => Some("cfg_target_has_reliable_f16_f128"),
                "ub_checks" => Some("cfg_ub_checks"),
                _ => None,
            };
            if gate.is_some_and(|feature| !allowed(feature, offset)) {
                return Err(Diagnostic {
                    offset,
                    message: "documentation predicate requires its cfg feature or actual macro allowance",
                });
            }
        }
        if name == "target_has_atomic_load_store"
            && view.expansion.is_some_and(|facts| {
                !facts.atomic && !facts.allowance.is_some_and(|allow| allow(offset))
            })
        {
            return Err(Diagnostic {
                offset,
                message: ATOMIC_GATE,
            });
        }
        Ok(self.has(name, value))
    }

    fn compound(
        &self,
        view: View<'_>,
        args: &mut Siblings<'_>,
        name: &str,
        start: Offset,
        end: Offset,
        depth: usize,
    ) -> Result<bool, Diagnostic> {
        let error = |message| Diagnostic {
            offset: start,
            message,
        };
        if depth == MAX_PREDICATE_DEPTH {
            return Err(error("cfg predicate nesting limit exceeded"));
        }
        let operator = match name {
            "all" => Operator::All,
            "any" => Operator::Any,
            "not" => Operator::Not,
            _ => return Err(error("unknown cfg predicate operator")),
        };
        let mut result = matches!(operator, Operator::All);
        let mut count = 0;
        while args.peek().is_some() {
            let (operand, _) = self.read_argument(view, args, end, depth + 1)?;
            count += 1;
            match operator {
                Operator::All => result &= operand,
                Operator::Any => result |= operand,
                Operator::Not => result = !operand,
            }
        }
        if matches!(operator, Operator::Not) && count != 1 {
            return Err(error("not requires exactly one cfg predicate"));
        }
        Ok(result)
    }
}

enum Operator {
    All,
    Any,
    Not,
}

fn cfg_captured_string(
    source: &Source,
    token: Option<Lexed>,
    offset: Offset,
) -> Result<Cow<'_, [u8]>, Diagnostic> {
    let token = token
        .filter(|token| matches!(token.token.kind, Kind::String | Kind::RawString))
        .ok_or(Diagnostic {
            offset,
            message: "expected captured string literal",
        })?;
    cfg_string(source, Some(token), offset)
}

fn cfg_string(
    source: &Source,
    lexed: Option<Lexed>,
    offset: Offset,
) -> Result<Cow<'_, [u8]>, Diagnostic> {
    if let Some(lexed) = lexed
        && matches!(lexed.token.kind, Kind::String | Kind::RawString)
    {
        let Some(Literal::String(StringKind::Utf8, value)) = literal::decode(source, lexed)? else {
            unreachable!("ordinary string tokens decode as UTF-8 strings");
        };
        return Ok(value);
    }
    Err(Diagnostic {
        offset,
        message: "expected cfg string",
    })
}

fn controlled(name: &str) -> bool {
    name.starts_with("target_")
        || matches!(
            name,
            "unix"
                | "windows"
                | "panic"
                | "debug_assertions"
                | "test"
                | "proc_macro"
                | "overflow_checks"
                | "ub_checks"
                | "contract_checks"
                | "fmt_debug"
                | "sanitize"
                | "sanitizer_cfi_generalize_pointers"
                | "sanitizer_cfi_normalize_integers"
                | "relocation_model"
        )
}

/// One fixed cfg of the target table. `gated` marks a name that stable rustc
/// hides from `--print cfg` behind a feature gate.
struct TargetCfg {
    name: &'static str,
    value: Option<&'static str>,
    gated: bool,
}

const fn stable(name: &'static str, value: &'static str) -> TargetCfg {
    TargetCfg {
        name,
        value: Some(value),
        gated: false,
    }
}

const fn gated(name: &'static str, value: Option<&'static str>) -> TargetCfg {
    TargetCfg {
        name,
        value,
        gated: true,
    }
}

// Baseline x86_64-unknown-linux-gnu course profile: every fixed cfg that
// evaluation holds true, which `--print cfg` also lists. Supported atomic
// widths have their natural alignment, and all support loads and stores.
const TARGET: &[TargetCfg] = &[
    TargetCfg {
        name: "unix",
        value: None,
        gated: false,
    },
    stable("target_abi", ""),
    stable("target_arch", "x86_64"),
    stable("target_endian", "little"),
    stable("target_env", "gnu"),
    stable("target_family", "unix"),
    stable("target_feature", "fxsr"),
    stable("target_feature", "sse"),
    stable("target_feature", "sse2"),
    gated("target_has_atomic", None),
    stable("target_has_atomic", "8"),
    stable("target_has_atomic", "16"),
    stable("target_has_atomic", "32"),
    stable("target_has_atomic", "64"),
    stable("target_has_atomic", "ptr"),
    gated("target_has_atomic_load_store", None),
    gated("target_has_atomic_load_store", Some("8")),
    gated("target_has_atomic_load_store", Some("16")),
    gated("target_has_atomic_load_store", Some("32")),
    gated("target_has_atomic_load_store", Some("64")),
    gated("target_has_atomic_load_store", Some("ptr")),
    stable("target_has_atomic_primitive_alignment", "8"),
    stable("target_has_atomic_primitive_alignment", "16"),
    stable("target_has_atomic_primitive_alignment", "32"),
    stable("target_has_atomic_primitive_alignment", "64"),
    stable("target_has_atomic_primitive_alignment", "ptr"),
    stable("target_os", "linux"),
    stable("target_pointer_width", "64"),
    stable("target_vendor", "unknown"),
];

pub(crate) fn baseline_target_feature(value: &[u8]) -> bool {
    fixed_option("target_feature", Some(value))
}

fn fixed_option(name: &str, value: Option<&[u8]>) -> bool {
    TARGET
        .iter()
        .any(|cfg| cfg.name == name && cfg.value.map(str::as_bytes) == value)
}

impl Options {
    /// Every cfg this configuration evaluates as true, as rustc's
    /// `--print cfg` lists them: `name` or `name="value"`, sorted. Without
    /// `nightly`, the names stable rustc gates are left out.
    pub(crate) fn printed(&self, nightly: bool) -> Vec<String> {
        let mut lines = Vec::new();
        let panic = if self.unwind { "unwind" } else { "abort" };
        lines.push(format!("panic=\"{panic}\""));
        for (name, on) in [
            ("debug_assertions", self.build.debug_assertions),
            ("proc_macro", self.build.proc_macro),
            ("test", self.test_enabled()),
            ("overflow_checks", self.overflow_checks && nightly),
        ] {
            if on {
                lines.push(name.into());
            }
        }
        for cfg in TARGET.iter().filter(|cfg| nightly || !cfg.gated) {
            lines.push(match cfg.value {
                Some(value) => format!("{}=\"{value}\"", cfg.name),
                None => cfg.name.into(),
            });
        }
        for (name, option) in &self.custom {
            if option.flag {
                lines.push(name.to_string());
            }
            for value in &option.values {
                lines.push(format!("{name}=\"{}\"", String::from_utf8_lossy(value)));
            }
        }
        lines.sort_unstable();
        lines.dedup();
        lines
    }
}

#[cfg(test)]
mod target_table_tests {
    use super::{BuildCfgs, Options, TARGET};

    fn split(line: &str) -> (&str, Option<&[u8]>) {
        match line.split_once('=') {
            Some((name, value)) => (name, Some(value.trim_matches('"').as_bytes())),
            None => (line, None),
        }
    }

    #[test]
    fn printed_cfgs_are_exactly_the_evaluated_ones() {
        let mut options = Options {
            build: BuildCfgs {
                debug_assertions: true,
                proc_macro: false,
            },
            unwind: true,
            ..Options::default()
        };
        options
            .custom
            .entry("feature".into())
            .or_default()
            .values
            .insert(b"extra".as_slice().into());
        for nightly in [false, true] {
            let printed = options.printed(nightly);
            for line in &printed {
                let (name, value) = split(line);
                assert!(options.has(name, value), "{line} is printed but false");
            }
            for cfg in TARGET {
                let value = cfg.value.map(str::as_bytes);
                assert!(options.has(cfg.name, value));
                let line = match cfg.value {
                    Some(value) => format!("{}=\"{value}\"", cfg.name),
                    None => cfg.name.to_owned(),
                };
                assert_eq!(printed.contains(&line), nightly || !cfg.gated, "{line}");
            }
        }
        // Names the table leaves out evaluate as false and are not printed.
        for (name, value) in [
            ("windows", None),
            ("target_os", Some(b"macos".as_slice())),
            ("target_feature", Some(b"avx2")),
            ("target_feature", Some(b"x87")),
            ("target_has_atomic", Some(b"128")),
            ("target_has_atomic_equal_alignment", Some(b"64")),
            ("target_thread_local", None),
            ("ub_checks", None),
            ("proc_macro", None),
        ] {
            assert!(!options.has(name, value), "{name}");
        }
        assert!(
            !options
                .printed(true)
                .iter()
                .any(|line| line.starts_with("proc_macro"))
        );
    }
}
