use std::ops::Range;

use crate::cfg::ExpansionFacts;
use crate::parser::FragmentKind;
use crate::source::Spelling;
use crate::token_tree::{Delimiter, Siblings, TreeId, TreeKind};

use super::{
    Context, Error, ExpandResult, MacroEvent, MacroSite, NodeId, Offset, Session, Span, Task,
    TokenKind, parser,
};

impl Session<'_> {
    pub(super) fn cfg_select(
        &mut self,
        task: Task,
        context: Context,
        capture: u32,
    ) -> ExpandResult<(NodeId, Vec<MacroEvent>)> {
        let id = task.site.file;
        let file = self.graph.modules.file(id);
        let forest = &file.arena.forest;
        let group = file.arena.captures[capture as usize].start;
        let outer = forest.nodes[group as usize].span;
        let end = outer.end - 1;
        let atomic = self.crate_atomic();
        let expansion = &*self.expansion;
        let allowance = |offset| expansion.allows_atomic_at(id, offset);
        let facts = ExpansionFacts {
            atomic,
            allowance: Some(&allowance),
            captured: Some(&self.opaque),
        };
        let mut terms = forest.group_contents(group);
        let mut selected = None;
        while terms.peek().is_some() {
            let matches = self
                .options
                .select_predicate(&file.source, &mut terms, end, facts)
                .map_err(|error| self.diagnostic(id, error, Some(context)))?;
            if !terms.eat(&file.source, TokenKind::Punctuation, "=>") {
                return Err(self.error(
                    id,
                    terms.offset(end),
                    "cfg_select predicate requires =>",
                    Some(context),
                ));
            }
            let Some((first, tree)) = terms.peek() else {
                return Err(self.error(id, end, "cfg_select arm requires a body", Some(context)));
            };
            let (span, tokens) = if matches!(tree.kind, TreeKind::Group(Delimiter::Brace)) {
                terms.next();
                (
                    Span {
                        start: tree.span.start + 1,
                        end: tree.span.end - 1,
                    },
                    first + 1..tree.after(first),
                )
            } else {
                let kind = match task.grammar {
                    MacroSite::Type => FragmentKind::Ty,
                    MacroSite::Pattern => FragmentKind::Pat,
                    _ => FragmentKind::Expr,
                };
                let mut classified =
                    forest.classified(first..forest.nodes[group as usize].after(group));
                let (_, stop) = parser::parse_fragment(
                    Spelling::Physical(&file.source),
                    &mut classified,
                    kind,
                    &mut crate::syntax::Arena::default(),
                    &mut self.parser,
                    tree.span.start,
                    end,
                    Some(&self.opaque),
                )
                .map_err(|error| {
                    expansion.diagnostic(self.graph, Error::syntax(id, error), Some(context))
                })?;
                cfg_select_arm_end(&mut terms, first, tree.span.start, stop.unwrap_or(end))
            };
            let braced = matches!(tree.kind, TreeKind::Group(Delimiter::Brace));
            if !terms.eat(&file.source, TokenKind::Punctuation, ",")
                && !braced
                && terms.peek().is_some()
            {
                return Err(self.error(
                    id,
                    terms.offset(end),
                    "expected a comma after cfg_select arm",
                    Some(context),
                ));
            }
            if matches && selected.is_none() {
                selected = Some((span, tokens));
            }
        }
        let Some((span, tokens)) = selected else {
            return Err(self.error(
                id,
                outer.start,
                "none of the cfg_select predicates evaluated to true",
                Some(context),
            ));
        };
        self.tokens.clear();
        self.tokens.extend(forest.classified(tokens));
        self.expansion.calls[context as usize - 1].generated = span;
        self.parse_output(task, context, span)
    }
}

fn cfg_select_arm_end(
    terms: &mut Siblings<'_>,
    first: TreeId,
    start: Offset,
    end: Offset,
) -> (Span, Range<TreeId>) {
    while terms.peek().is_some_and(|(_, tree)| tree.span.start < end) {
        terms.next();
    }
    (Span { start, end }, first..terms.next_id())
}
