use crate::syntax::Relocation;

use super::{
    Context, ExpandResult, Lexed, MacroEvent, NodeId, NonZeroU32, Origin, Session, Span, Task,
    Token, TokenKind,
};

impl Session<'_> {
    pub(super) fn forward_panic(
        &mut self,
        task: Task,
        context: Context,
        capture: u32,
        target: &str,
    ) -> ExpandResult<(NodeId, Vec<MacroEvent>)> {
        let id = task.site.file;
        let file = self.graph.modules.file(id);
        let group = file.arena.captures[capture as usize].start;
        let tree = &file.arena.forest.nodes[group as usize];
        let range = group..tree.after(group);
        let original = tree.span;
        let call = &self.expansion.calls[context as usize - 1];
        let site = call.original;
        let target_path = format!("$crate::panic::{target}!");
        let generated = self.append(id, &target_path, context)?;
        let arguments = self.copy(id, id, original, context)?;
        let relocation = Relocation {
            from: original.start,
            to: arguments.start,
        };

        self.tokens.clear();
        let mut start = generated.start;
        for (text, kind) in [
            ("$crate", TokenKind::CrateRoot),
            ("::", TokenKind::Punctuation),
            ("panic", TokenKind::Identifier),
            ("::", TokenKind::Punctuation),
            (target, TokenKind::Identifier),
            ("!", TokenKind::Punctuation),
        ] {
            let end = start + u32::try_from(text.len())?;
            self.tokens.push(Lexed {
                token: Token {
                    kind,
                    span: Span { start, end },
                },
                suffix_start: end,
            });
            start = end;
        }
        let forest = &self.graph.modules.file(id).arena.forest;
        self.tokens
            .extend(forest.classified(range).map(|mut token| {
                token.token.span = relocation.span(token.token.span);
                if token.token.kind != TokenKind::OpaqueFragment {
                    token.suffix_start = relocation.offset(token.suffix_start);
                }
                token
            }));
        self.expansion.origins[id.index()].extend([
            Origin {
                span: generated,
                file: id,
                source: site,
                context: NonZeroU32::new(context),
                include: None,
            },
            Origin {
                span: arguments,
                file: id,
                source: original,
                context: None,
                include: None,
            },
        ]);
        let span = Span {
            start: generated.start,
            end: arguments.end,
        };
        self.expansion.calls[context as usize - 1].generated = span;
        self.parse_output(task, context, span)
    }
}
