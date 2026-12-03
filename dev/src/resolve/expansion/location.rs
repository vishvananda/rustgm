//! Physical builtin locations follow complete captured spans and template calls.
use super::{Engine, Error, Location, Sources};
impl<S: Sources> Engine<'_, S> {
    pub(super) fn token_joint(
        &self,
        file: super::FileId,
        token: crate::lex::token::Token,
    ) -> Result<bool, crate::lex::token::LexError> {
        crate::expand::stringify::Sources::joint(
            &TokenSources {
                package: &self.loader.package,
                captures: &self.captures,
            },
            file,
            token,
        )
    }
    pub(super) fn module_path(&self, mut module: super::ModuleId) -> String {
        let package = &self.loader.package;
        let mut parts = Vec::new();
        while let Some(parent) = package.modules[module.0 as usize].parent {
            parts.push(package.modules[module.0 as usize].name);
            module = parent;
        }
        let mut path = package.root_name(module).to_owned();
        for name in parts.into_iter().rev() {
            path.push_str("::");
            path.push_str(package.names.get(name));
        }
        path
    }

    pub(super) fn call_location(&self, location: Location) -> Result<Location, Error> {
        physical_location(&self.loader.package, &self.invocations, location, &mut 0)
    }
}

impl super::Report {
    /// Where a call at `source` reports its caller: a method call from its
    /// method name on, any other expression as a whole. Follow the same
    /// authenticated expansion call sites used by file/line builtins.
    pub(crate) fn physical_call_location(
        &self,
        source: super::NodeKey,
        steps: &mut usize,
    ) -> Result<Location, Error> {
        use crate::syntax::ast::Kind;
        let unit = self
            .package
            .units
            .get(source.file.0 as usize)
            .ok_or_else(|| Error::unlocated("physical source file disappeared"))?;
        let nodes = &unit.configured.ast.nodes;
        let node = nodes
            .get(source.node.get() as usize)
            .ok_or_else(|| Error::unlocated("physical source node disappeared"))?;
        if unit.configured.active.get(source.node.get() as usize) != Some(&true) {
            return Err(Error::unlocated("physical source node is inactive"));
        }
        let start = match node.kind {
            Kind::MethodCall { name, .. } => name.start,
            Kind::GenericMethodCall { method, .. } => {
                nodes
                    .get(method.get() as usize)
                    .ok_or_else(|| Error::unlocated("physical method name disappeared"))?
                    .span
                    .start
            }
            _ => node.span.start,
        };
        physical_location(
            &self.package,
            &self.invocations,
            Location {
                file: source.file,
                span: super::Span {
                    start,
                    end: node.span.end,
                },
            },
            steps,
        )
    }
}
fn physical_location(
    package: &super::Package,
    invocations: &[super::Invocation],
    mut location: Location,
    steps: &mut usize,
) -> Result<Location, Error> {
    for _ in 0..4096 {
        *steps = steps.saturating_add(1);
        let Some(first) = package.origin(location.file, location.span.start) else {
            return Ok(location);
        };
        let context = if location.span.end <= first.generated.end {
            (first.introduction.0 != 0).then_some(first.introduction)
        } else {
            let origins = &package.unit(location.file).origins;
            let start =
                origins.partition_point(|origin| origin.generated.end <= location.span.start);
            origins[start..]
                .iter()
                .take_while(|origin| origin.generated.start < location.span.end)
                .find_map(|origin| (origin.introduction.0 != 0).then_some(origin.introduction))
        };
        if let Some(context) = context.filter(|context| context.0 != 0) {
            let call = invocations.get(context.0 as usize - 1).ok_or_else(|| {
                Error::at(
                    location.file,
                    location.span.start,
                    "invalid builtin expansion context",
                )
            })?;
            location = Location {
                file: call.node.file,
                span: call.original,
            };
            continue;
        }
        let delta = location.span.start - first.generated.start;
        let extent = first.original.span.end - first.original.span.start;
        let end_delta = location.span.end - first.generated.start;
        location = Location {
            file: first.original.file,
            span: super::Span {
                start: first.original.span.start + delta.min(extent),
                end: first.original.span.start + end_delta.min(extent),
            },
        };
    }
    Err(Error::at(
        location.file,
        location.span.start,
        "builtin source provenance exceeds 4096",
    ))
}

pub(super) struct TokenSources<'a> {
    pub(super) package: &'a super::Package,
    pub(super) captures: &'a crate::expand::registry::Registry,
}
impl crate::expand::stringify::Sources for TokenSources<'_> {
    fn source(&self, file: super::FileId) -> &str {
        self.package.unit(file).source.text()
    }
    fn capture(
        &self,
        id: crate::lex::token::ExpansionId,
    ) -> Result<(super::FileId, &[crate::lex::token::Token]), crate::lex::token::LexError> {
        self.captures.tokens(id)
    }
    fn joint(
        &self,
        file: super::FileId,
        token: crate::lex::token::Token,
    ) -> Result<bool, crate::lex::token::LexError> {
        Ok(match self.resolve(file, token)? {
            Resolved::Tail(tail) => {
                !tail.starts_with("//")
                    && !tail.starts_with("/*")
                    && tail
                        .chars()
                        .next()
                        .is_some_and(|ch| !crate::lex::is_whitespace(ch))
            }
            Resolved::Fixed(joint) => joint,
        })
    }
}

/// Where a token's spacing comes from.
enum Resolved<'a> {
    /// The source text after the token's physical spelling.
    Tail(&'a str),
    /// Spacing an expansion fixed.
    Fixed(bool),
}

impl TokenSources<'_> {
    fn resolve(
        &self,
        mut file: super::FileId,
        token: crate::lex::token::Token,
    ) -> Result<Resolved<'_>, crate::lex::token::LexError> {
        let mut span = super::Span {
            start: token.start,
            end: token.end,
        };
        for _ in 0..4096 {
            let Some(origin) = self.package.origin(file, span.start) else {
                let tail = self
                    .package
                    .unit(file)
                    .source
                    .text()
                    .get(span.end as usize..)
                    .ok_or_else(|| {
                        crate::syntax::token_tree::error(span.end, "invalid token spacing source")
                    })?;
                return Ok(Resolved::Tail(tail));
            };
            if let Some(joint) = origin.joint {
                return Ok(Resolved::Fixed(joint));
            }
            // A transcribed definition token is alone, but its group keeps its
            // delimiter spacing, except that rustc's transcriber always spaces
            // after a bracket group (its `hex-literal` workaround).
            let kept = matches!(
                token.kind,
                crate::lex::token::Kind::Punctuation(
                    crate::lex::token::Punctuation::OpenParen
                        | crate::lex::token::Punctuation::CloseParen
                        | crate::lex::token::Punctuation::OpenBrace
                        | crate::lex::token::Punctuation::CloseBrace
                        | crate::lex::token::Punctuation::OpenBracket
                )
            );
            if (origin.introduction.0 != 0 && !kept)
                || origin.generated.end - origin.generated.start
                    != origin.original.span.end - origin.original.span.start
            {
                return Ok(Resolved::Fixed(false));
            }
            span = super::Span {
                start: origin.original.span.start + span.start - origin.generated.start,
                end: origin.original.span.start + span.end - origin.generated.start,
            };
            file = origin.original.file;
        }
        Err(crate::syntax::token_tree::error(
            token.start,
            "token spacing provenance exceeds 4096",
        ))
    }
    /// Whether the source token after this one is punctuation, as rustc's
    /// lexer decides `Joint` against `JointHidden`; `None` when an expansion
    /// fixed the spacing and the source no longer says.
    pub(super) fn punctuation_follows(
        &self,
        file: super::FileId,
        token: crate::lex::token::Token,
    ) -> Result<Option<bool>, crate::lex::token::LexError> {
        Ok(match self.resolve(file, token)? {
            Resolved::Tail(tail) => Some(tail.bytes().next().is_some_and(|byte| {
                b"=<>!~+-*/%^&|@.,;:#$?".contains(&byte)
                    && !tail.starts_with("//")
                    && !tail.starts_with("/*")
            })),
            Resolved::Fixed(_) => None,
        })
    }
}
impl<S: Sources> Engine<'_, S> {
    pub(super) fn stringify(
        &self,
        file: super::FileId,
        input: &super::Input,
    ) -> Result<String, Error> {
        crate::expand::stringify::render(
            file,
            &input.tokens,
            &TokenSources {
                package: &self.loader.package,
                captures: &self.captures,
            },
        )
        .map_err(|e| Error::at(file, e.offset, e.message))
    }
}
