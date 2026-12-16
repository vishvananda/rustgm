//! Measurements use the same source decoder, lexer, configuration and parser
//! as the listings. Publish a summary only after the whole input succeeds.
use super::{Failure, Invocation, Mode, Source};
use crate::{lexer::Lexer, literal, parser};

impl Invocation {
    pub(super) fn syntax_counts(&self, source: &Source) -> Result<(), Failure> {
        let bytes = source.len();
        match &self.mode {
            Mode::Tokens => {
                let mut lexer = Lexer::new(source);
                let mut tokens = 0usize;
                while lexer.next_token().map_err(Failure::Diagnostic)?.is_some() {
                    tokens += 1;
                }
                self.listing(|out| writeln!(out, "tokens {tokens} bytes {bytes}"))
            }
            Mode::Literals => {
                let mut lexer = Lexer::new(source);
                let mut literals = 0usize;
                while let Some(token) = lexer.next_with_suffix().map_err(Failure::Diagnostic)? {
                    if literal::decode(source, token)
                        .map_err(Failure::Diagnostic)?
                        .is_some()
                    {
                        literals += 1;
                    }
                }
                self.listing(|out| writeln!(out, "literals {literals} bytes {bytes}"))
            }
            Mode::Ast => {
                let (arena, _) = parser::parse(source).map_err(Failure::Diagnostic)?;
                let (nodes, edges) = arena.path_mark();
                self.listing(|out| {
                    writeln!(
                        out,
                        "nodes {nodes} edges {edges} captures {} bytes {bytes}",
                        arena.captures.len()
                    )
                })
            }
            Mode::CrateAst(options) => {
                let (arena, _, config) =
                    parser::parse_crate(source, options).map_err(Failure::Diagnostic)?;
                let active = arena
                    .nodes()
                    .filter(|(id, _)| config.is_active(*id))
                    .count();
                self.listing(|out| {
                    writeln!(
                        out,
                        "nodes {} active {active} attributes {} bytes {bytes}",
                        arena.len(),
                        config.effects.len()
                    )
                })
            }
            Mode::TokenTrees(options) => {
                let (forest, attributes) =
                    crate::tree_output::analyze(source, options).map_err(Failure::Diagnostic)?;
                self.listing(|out| {
                    writeln!(
                        out,
                        "trees {} attributes {} bytes {bytes}",
                        forest.nodes.len(),
                        attributes.records.len()
                    )
                })
            }
            Mode::Expanded(options) => {
                let expansion =
                    crate::macros::analyze(source, options).map_err(Failure::macro_analysis)?;
                let mut captures = 0usize;
                let mut pieces = 0usize;
                for call in &expansion.invocations {
                    captures += call.matched.captures.len();
                    pieces += call.pieces.len();
                }
                self.listing(|out| writeln!(out, "definitions {} invocations {} captures {captures} pieces {pieces} bytes {bytes}", expansion.definitions.len(), expansion.invocations.len()))
            }
            _ => Err(Failure::Usage("expected a syntax mode")),
        }
    }
}
