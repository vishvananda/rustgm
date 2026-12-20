use std::num::NonZeroU32;

use crate::attribute::{Attribute, Input, Syntax};
use crate::lexer::Kind;
use crate::source::{Offset, Source};
use crate::syntax::items::ItemKind;
use crate::syntax::{Arena, Attachment, NodeId, Syntax as Node};
use crate::token_tree::{Delimiter, TreeId, TreeKind};

#[derive(Clone, Copy)]
pub(crate) struct BodyAttribute {
    pub(crate) offset: Offset,
    pub(crate) kind: BodyAttributeKind,
    pub(crate) unsafe_wrapped: bool,
}

#[derive(Clone, Copy)]
pub(crate) enum Inline {
    Hint,
    Always,
    Never,
    Invalid,
}

#[derive(Clone, Copy)]
pub(crate) enum MustUse {
    Word,
    String(TreeId),
    InvalidString,
    InvalidForm,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Level {
    Allow,
    Warn,
    Deny,
    Forbid,
    Expect,
}

#[derive(Clone, Copy)]
pub(crate) enum Directive {
    Const,
    Move,
    UnmatchedArgs,
}

#[derive(Clone, Copy)]
pub(crate) enum BodyAttributeKind {
    Test {
        word: bool,
    },
    Bench,
    TestCase,
    Inline(Inline),
    Cold,
    MustUse(MustUse),
    TrackCaller {
        word: bool,
    },
    // `#[rustc_inherit_overflow_checks]`: the function's arithmetic follows
    // the overflow checks of the crate it is instantiated into.
    InheritOverflowChecks,
    // `#[thread_local]`: each thread has its own copy of the static.
    ThreadLocal,
    Naked {
        word: bool,
    },
    Lint(Level, Option<TreeId>),
    Linkage(LinkageAttribute, Option<TreeId>),
    TraitDiagnostic {
        internal: bool,
        group: Option<NonZeroU32>,
        name: Offset,
    },
    DiagnosticDirective(Directive, Option<TreeId>),
    Documentation {
        group: TreeId,
        end: Offset,
    },
    PrimitiveDocumentation {
        value: Option<TreeId>,
        name_value: bool,
    },
    WordPath {
        start: TreeId,
        end: TreeId,
        first_node: NodeId,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LinkageAttribute {
    NoMangle,
    StdInternalSymbol,
    ExportName,
    LinkName,
    SymbolLinkage,
    NativeLibrary,
    PanicHandler,
}

impl BodyAttribute {
    pub(super) fn read(
        source: &Source,
        arena: &Arena,
        attachment: &Attachment,
        record: &Attribute,
    ) -> Option<Self> {
        use BodyAttributeKind::{
            Bench, DiagnosticDirective, Documentation, InheritOverflowChecks, Inline, Linkage,
            Lint, MustUse, Naked, PrimitiveDocumentation, Test, TestCase, ThreadLocal, TrackCaller,
            TraitDiagnostic, WordPath,
        };

        let Syntax::Meta { path, input } = &record.syntax else {
            return None;
        };
        let word = |id: TreeId| {
            let raw = source.spelling(arena.forest.nodes[id as usize].span);
            raw.strip_prefix("r#").unwrap_or(raw)
        };

        let diagnostic_group = || match input {
            Input::Group(group) if paren(arena, *group) => NonZeroU32::new(*group),
            _ => None,
        };
        let kind = match path.end - path.start {
            1 => match word(path.start) {
                "test"
                    if record.unsafe_wrapped
                        || !matches!(input, Input::Word)
                        || !free_function(arena, attachment.owner) =>
                {
                    Test {
                        word: matches!(input, Input::Word),
                    }
                }
                "bench" => Bench,
                "test_case" => TestCase,
                "cold" if matches!(input, Input::Word) => BodyAttributeKind::Cold,
                "inline" => Inline(match input {
                    Input::Word => self::Inline::Hint,
                    Input::Group(group) if paren(arena, *group) => {
                        let mut children = arena.forest.group_contents(*group);
                        match (children.next(), children.next()) {
                            (Some((id, _)), None) if word(id) == "always" => self::Inline::Always,
                            (Some((id, _)), None) if word(id) == "never" => self::Inline::Never,
                            _ => self::Inline::Invalid,
                        }
                    }
                    _ => self::Inline::Invalid,
                }),
                "must_use" => MustUse(match input {
                    Input::Word => self::MustUse::Word,
                    Input::Value(range) if range.end - range.start == 1 => {
                        match arena.forest.nodes[range.start as usize].kind {
                            TreeKind::Leaf(Kind::String | Kind::RawString) => {
                                self::MustUse::String(range.start)
                            }
                            _ => self::MustUse::InvalidString,
                        }
                    }
                    Input::Value(_) => self::MustUse::InvalidString,
                    Input::Group(_) => self::MustUse::InvalidForm,
                }),
                "track_caller" => TrackCaller {
                    word: matches!(input, Input::Word),
                },
                "rustc_inherit_overflow_checks" if matches!(input, Input::Word) => {
                    InheritOverflowChecks
                }
                "thread_local" if matches!(input, Input::Word) => ThreadLocal,
                "no_mangle" => Linkage(LinkageAttribute::NoMangle, None),
                "rustc_std_internal_symbol" if matches!(input, Input::Word) => {
                    Linkage(LinkageAttribute::StdInternalSymbol, None)
                }
                "naked" => Naked {
                    word: matches!(input, Input::Word),
                },
                "panic_handler" if matches!(input, Input::Word) => {
                    Linkage(LinkageAttribute::PanicHandler, None)
                }
                "link" => Linkage(
                    LinkageAttribute::NativeLibrary,
                    diagnostic_group().map(NonZeroU32::get),
                ),
                "export_name" | "link_name" | "linkage" => {
                    let kind = match word(path.start) {
                        "export_name" => LinkageAttribute::ExportName,
                        "link_name" => LinkageAttribute::LinkName,
                        _ => LinkageAttribute::SymbolLinkage,
                    };
                    // The first value token. A longer or forwarded value is
                    // also expanded and found again through this token.
                    let token = match input {
                        Input::Value(range) => Some(range.start),
                        _ => None,
                    };
                    Linkage(kind, token)
                }
                "allow" | "warn" | "deny" | "forbid" | "expect" => {
                    let level = match word(path.start) {
                        "allow" => Level::Allow,
                        "warn" => Level::Warn,
                        "deny" => Level::Deny,
                        "forbid" => Level::Forbid,
                        _ => Level::Expect,
                    };
                    Lint(level, diagnostic_group().map(NonZeroU32::get))
                }
                "rustc_on_unimplemented" => TraitDiagnostic {
                    internal: true,
                    group: diagnostic_group(),
                    name: arena.forest.nodes[path.start as usize].span.start,
                },
                "doc" => {
                    let group = diagnostic_group()?.get();
                    arena
                        .forest
                        .group_contents(group)
                        .any(|(id, _)| matches!(word(id), "cfg" | "auto_cfg" | "notable_trait"))
                        .then_some(Documentation {
                            group,
                            end: record.span.end,
                        })?
                }
                "rustc_doc_primitive" => PrimitiveDocumentation {
                    name_value: matches!(input, Input::Value(_)),
                    value: match input {
                        Input::Value(range) if range.end - range.start == 1 => Some(range.start),
                        _ => None,
                    },
                },
                _ if matches!(input, Input::Word) && function_owner(arena, attachment.owner) => {
                    WordPath {
                        start: path.start,
                        end: path.end,
                        first_node: attachment.first_node,
                    }
                }
                _ => return None,
            },
            3 if word(path.start) == "diagnostic" => match word(path.end - 1) {
                "on_unimplemented" => TraitDiagnostic {
                    internal: false,
                    group: diagnostic_group(),
                    name: arena.forest.nodes[path.start as usize].span.start,
                },
                "on_const" => {
                    DiagnosticDirective(Directive::Const, diagnostic_group().map(NonZeroU32::get))
                }
                "on_move" => {
                    DiagnosticDirective(Directive::Move, diagnostic_group().map(NonZeroU32::get))
                }
                "on_unmatched_args" => DiagnosticDirective(
                    Directive::UnmatchedArgs,
                    diagnostic_group().map(NonZeroU32::get),
                ),
                _ => return None,
            },
            _ if matches!(input, Input::Word) && function_owner(arena, attachment.owner) => {
                WordPath {
                    start: path.start,
                    end: path.end,
                    first_node: attachment.first_node,
                }
            }
            _ => return None,
        };
        Some(Self {
            offset: record.span.start,
            kind,
            unsafe_wrapped: record.unsafe_wrapped,
        })
    }

    pub(super) fn relocate(
        self,
        installed: &crate::syntax::Installed,
        trees: u32,
        spans: crate::syntax::Relocation,
    ) -> Self {
        use BodyAttributeKind::{
            DiagnosticDirective, Documentation, Linkage, Lint, MustUse, PrimitiveDocumentation,
            TraitDiagnostic, WordPath,
        };
        let kind = match self.kind {
            MustUse(self::MustUse::String(id)) => MustUse(self::MustUse::String(id + trees)),
            Lint(level, group) => Lint(level, group.map(|id| id + trees)),
            Linkage(kind, token) => Linkage(kind, token.map(|id| id + trees)),
            TraitDiagnostic {
                internal,
                group,
                name,
            } => TraitDiagnostic {
                internal,
                group: group.map(|id| crate::arena_index::advance(id, trees)),
                name: spans.offset(name),
            },
            DiagnosticDirective(kind, group) => {
                DiagnosticDirective(kind, group.map(|id| id + trees))
            }
            Documentation { group, end } => Documentation {
                group: group + trees,
                end: spans.offset(end),
            },
            PrimitiveDocumentation { value, name_value } => PrimitiveDocumentation {
                value: value.map(|id| id + trees),
                name_value,
            },
            WordPath {
                start,
                end,
                first_node,
            } => WordPath {
                start: start + trees,
                end: end + trees,
                first_node: installed.node(first_node),
            },
            other => other,
        };
        Self {
            offset: spans.offset(self.offset),
            kind,
            ..self
        }
    }
}

fn paren(arena: &Arena, group: TreeId) -> bool {
    matches!(
        arena.forest.nodes[group as usize].kind,
        TreeKind::Group(Delimiter::Paren)
    )
}

fn function_qualifiers(
    arena: &Arena,
    mut owner: NodeId,
) -> Option<&crate::syntax::items::FunctionQualifiers> {
    while let Node::Attributed(_, _, inner) = arena.node(owner).kind {
        owner = inner;
    }
    if let Node::Item(id, _) = arena.node(owner).kind
        && let ItemKind::Function { qualifiers, .. } = &arena.items.records[id.0 as usize].kind
    {
        return Some(qualifiers);
    }
    None
}

fn free_function(arena: &Arena, owner: NodeId) -> bool {
    function_qualifiers(arena, owner).is_some_and(|f| !f.associated)
}

fn function_owner(arena: &Arena, owner: NodeId) -> bool {
    function_qualifiers(arena, owner).is_some()
}
