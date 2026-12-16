use crate::lexer::{Kind, Lexed, Lexer, Token};
use crate::source::{Diagnostic, Missing, Offset, Source, Span, Spelling, output_index};

pub(crate) type TreeId = u32;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Delimiter {
    Paren,
    Bracket,
    Brace,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Style {
    Outer,
    Inner,
}

#[derive(Clone, Copy)]
pub(crate) enum TreeKind {
    Leaf(Kind),
    Group(Delimiter),
}

#[derive(Clone)]
pub(crate) struct Tree {
    pub(crate) span: Span,
    pub(crate) kind: TreeKind,
    // For a leaf this is its literal suffix boundary (end for other leaves).
    // For a group this is the first index beyond the subtree.
    boundary: u32,
}

impl Tree {
    pub(crate) fn after(&self, id: TreeId) -> TreeId {
        match self.kind {
            TreeKind::Leaf(_) => id + 1,
            TreeKind::Group(_) => self.boundary,
        }
    }

    pub(crate) fn lexed(&self) -> Option<Lexed> {
        let TreeKind::Leaf(kind) = self.kind else {
            return None;
        };
        Some(Lexed {
            token: Token {
                span: self.span,
                kind,
            },
            suffix_start: self.boundary,
        })
    }

    pub(crate) fn is(&self, source: &Source, kind: Kind, spelling: &str) -> bool {
        matches!(self.kind, TreeKind::Leaf(actual) if actual == kind)
            && source.spelling(self.span) == spelling
    }

    pub(crate) fn doc(&self) -> Option<(Style, Span)> {
        match self.kind {
            TreeKind::Leaf(kind) => Style::doc(kind, self.span),
            TreeKind::Group(_) => None,
        }
    }
}

impl Style {
    pub(crate) fn doc(kind: Kind, span: Span) -> Option<(Self, Span)> {
        let (style, trailer) = match kind {
            Kind::OuterLineDoc => (Self::Outer, 0),
            Kind::InnerLineDoc => (Self::Inner, 0),
            Kind::OuterBlockDoc => (Self::Outer, 2),
            Kind::InnerBlockDoc => (Self::Inner, 2),
            _ => return None,
        };
        Some((
            style,
            Span {
                start: span.start + 3,
                end: span.end - trailer,
            },
        ))
    }
}

pub(crate) fn check_doc(source: Spelling<'_>, span: Span, body: Span) -> Result<(), Diagnostic> {
    if source.spelling(body).as_bytes().contains(&b'\r') {
        return Err(Diagnostic {
            offset: span.start,
            message: "bare carriage return in documentation comment",
        });
    }
    Ok(())
}

#[derive(Default)]
pub(crate) struct Forest {
    pub(crate) nodes: Vec<Tree>,
}

pub(crate) struct Classified<'a> {
    forest: &'a Forest,
    next: TreeId,
    end: TreeId,
    groups: Vec<(TreeId, Offset)>,
}

impl Iterator for Classified<'_> {
    type Item = Lexed;

    fn next(&mut self) -> Option<Lexed> {
        if let Some(&(end, close)) = self.groups.last()
            && self.next == end
        {
            self.groups.pop();
            return Some(delimiter_token(close));
        }
        if self.next == self.end {
            return None;
        }
        let id = self.next;
        self.next += 1;
        let tree = &self.forest.nodes[id as usize];
        if let Some(lexed) = tree.lexed() {
            Some(lexed)
        } else {
            self.groups.push((tree.after(id), tree.span.end - 1));
            Some(delimiter_token(tree.span.start))
        }
    }
}

fn delimiter_token(start: Offset) -> Lexed {
    Lexed {
        token: Token {
            kind: Kind::Punctuation,
            span: Span {
                start,
                end: start + 1,
            },
        },
        suffix_start: start + 1,
    }
}

// Once the forest rows are written, attribute rows only need path leaves.
pub(crate) struct DumpedForest(Vec<Tree>);

impl DumpedForest {
    pub(crate) fn path(&self, range: std::ops::Range<TreeId>) -> &[Tree] {
        &self.0[range.start as usize..range.end as usize]
    }
}

impl Forest {
    pub(crate) fn siblings(&self, range: std::ops::Range<TreeId>) -> Siblings<'_> {
        Siblings {
            forest: self,
            next: range.start,
            end: range.end,
        }
    }

    pub(crate) fn classified(&self, range: std::ops::Range<TreeId>) -> Classified<'_> {
        Classified {
            forest: self,
            next: range.start,
            end: range.end,
            groups: Vec::new(),
        }
    }
    pub(crate) fn install(
        &mut self,
        source: &Self,
        range: std::ops::Range<TreeId>,
        spans: crate::syntax::Relocation,
    ) -> Result<std::ops::Range<TreeId>, Missing> {
        let start = output_index(self.nodes.len())?;
        let end = start
            .checked_add(range.end - range.start)
            .ok_or(Missing("relocated token tree range"))?;
        self.nodes.extend(
            source.nodes[range.start as usize..range.end as usize]
                .iter()
                .map(|tree| Tree {
                    span: spans.span(tree.span),
                    kind: tree.kind,
                    boundary: match tree.kind {
                        TreeKind::Group(_) => start + (tree.boundary - range.start),
                        TreeKind::Leaf(Kind::OpaqueFragment) => tree.boundary,
                        TreeKind::Leaf(_) => spans.offset(tree.boundary),
                    },
                }),
        );
        Ok(start..end)
    }
    pub(crate) fn collect(source: &Source) -> Result<Self, Diagnostic> {
        let mut lexer = Lexer::new(source);
        let mut forest = Self::default();
        forest.collect_from(
            Spelling::Physical(source),
            || lexer.next_significant(),
            false,
        )?;
        Ok(forest)
    }

    // The first token supplied by the caller is the invocation's opener.
    pub(crate) fn capture(
        &mut self,
        source: Spelling<'_>,
        next: impl FnMut() -> Result<Option<Lexed>, Diagnostic>,
    ) -> Result<std::ops::Range<TreeId>, Diagnostic> {
        let start = self.end();
        if let Err(error) = self.collect_from(source, next, true) {
            self.nodes.truncate(start as usize);
            return Err(error);
        }
        Ok(start..self.end())
    }

    fn collect_from(
        &mut self,
        source: Spelling<'_>,
        mut next: impl FnMut() -> Result<Option<Lexed>, Diagnostic>,
        captured: bool,
    ) -> Result<(), Diagnostic> {
        const NO_OPENER: TreeId = TreeId::MAX;

        let nodes = &mut self.nodes;
        // Consecutive opener IDs form a run. Its first node temporarily
        // links to the previous run, so capture needs no separate stack
        // allocation. All open-group spans and boundaries are finalized
        // before the forest is returned.

        let mut open = NO_OPENER;
        let mut run_start = NO_OPENER;
        while let Some(Lexed {
            token,
            suffix_start,
        }) = next()?
        {
            let Token { kind, span } = token;
            // Reserve the sentinel for the exclusive end of a full forest.
            let id = TreeId::try_from(nodes.len())
                .ok()
                .filter(|&id| id < NO_OPENER)
                .ok_or(Diagnostic {
                    offset: span.start,
                    message: "token tree index limit exceeded",
                })?;
            if kind == Kind::Punctuation {
                let (delimiter, opening) = match source.byte(span.start) {
                    b'(' => (Delimiter::Paren, true),
                    b'[' => (Delimiter::Bracket, true),
                    b'{' => (Delimiter::Brace, true),
                    b')' => (Delimiter::Paren, false),
                    b']' => (Delimiter::Bracket, false),
                    b'}' => (Delimiter::Brace, false),
                    _ => {
                        nodes.push(Tree {
                            span,
                            kind: TreeKind::Leaf(kind),
                            boundary: suffix_start,
                        });
                        continue;
                    }
                };
                if opening {
                    let mut node = Tree {
                        span,
                        kind: TreeKind::Group(delimiter),
                        boundary: 0,
                    };
                    if open == NO_OPENER || id != open + 1 {
                        node.span.end = run_start;
                        node.boundary = open;
                        run_start = id;
                    }
                    open = id;
                    nodes.push(node);
                } else {
                    if open == NO_OPENER {
                        return Err(Diagnostic {
                            offset: span.start,
                            message: "unexpected closing delimiter",
                        });
                    }
                    let group = &mut nodes[open as usize];
                    if !matches!(group.kind, TreeKind::Group(expected) if expected == delimiter) {
                        return Err(Diagnostic {
                            offset: span.start,
                            message: "mismatched closing delimiter",
                        });
                    }
                    if open == run_start {
                        open = group.boundary;
                        run_start = group.span.end;
                    } else {
                        open -= 1;
                    }
                    group.span.end = span.end;
                    group.boundary = id;
                    if captured && open == NO_OPENER {
                        return Ok(());
                    }
                }
            } else {
                let leaf = Tree {
                    span,
                    kind: TreeKind::Leaf(kind),
                    boundary: suffix_start,
                };
                if let Some((_, body)) = leaf.doc() {
                    check_doc(source, span, body)?;
                }
                nodes.push(leaf);
            }
        }
        if open != NO_OPENER {
            return Err(Diagnostic {
                offset: nodes[open as usize].span.start,
                message: if captured {
                    "unclosed captured delimiter"
                } else {
                    "unclosed delimiter"
                },
            });
        }

        Ok(())
    }

    pub(crate) fn group_contents(&self, id: TreeId) -> Siblings<'_> {
        self.roots().children(id)
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "collection and installation bound the forest length to TreeId::MAX"
    )]
    fn end(&self) -> TreeId {
        self.nodes.len() as TreeId
    }

    pub(crate) fn roots(&self) -> Siblings<'_> {
        Siblings {
            forest: self,
            next: 0,
            end: self.end(),
        }
    }

    pub(crate) fn dump<E>(
        mut self,
        mut write: impl FnMut(TreeId, usize, &Tree) -> Result<(), E>,
    ) -> Result<DumpedForest, E> {
        const NO_GROUP: TreeId = TreeId::MAX;
        let mut open = NO_GROUP;
        let mut open_end = Offset::MAX;
        let mut depth = 0;
        for id in 0..self.end() {
            let index = id as usize;
            let start = self.nodes[index].span.start;
            while start >= open_end {
                open = self.nodes[open as usize].boundary;
                open_end = if open == NO_GROUP {
                    Offset::MAX
                } else {
                    self.nodes[open as usize].span.end
                };
                depth -= 1;
            }

            let tree = &mut self.nodes[index];
            write(id, depth, tree)?;
            if matches!(tree.kind, TreeKind::Group(_)) && tree.boundary > id + 1 {
                // After its row, a group's boundary slot can link to the
                // previous opener. Normalized spans tell us when to pop it.
                tree.boundary = open;
                open = id;
                open_end = tree.span.end;
                depth += 1;
            }
        }
        Ok(DumpedForest(self.nodes))
    }
}

#[derive(Clone)]
pub(crate) struct Siblings<'forest> {
    forest: &'forest Forest,
    next: TreeId,
    end: TreeId,
}

impl<'forest> Siblings<'forest> {
    pub(crate) fn tree(&self, id: TreeId) -> &'forest Tree {
        &self.forest.nodes[id as usize]
    }

    pub(crate) fn children(&self, id: TreeId) -> Self {
        let group = self.tree(id);
        debug_assert!(matches!(group.kind, TreeKind::Group(_)));
        Self {
            forest: self.forest,
            next: id + 1,
            end: group.boundary,
        }
    }

    pub(crate) fn next_id(&self) -> TreeId {
        self.next
    }

    pub(crate) fn skip_rest(&mut self) {
        self.next = self.end;
    }

    pub(crate) fn peek(&self) -> Option<(TreeId, &'forest Tree)> {
        (self.next < self.end).then(|| (self.next, self.tree(self.next)))
    }

    pub(crate) fn offset(&self, end: Offset) -> Offset {
        self.peek().map_or(end, |(_, tree)| tree.span.start)
    }

    pub(crate) fn eat(&mut self, source: &Source, kind: Kind, spelling: &str) -> bool {
        if self
            .peek()
            .is_some_and(|(_, tree)| tree.is(source, kind, spelling))
        {
            self.next();
            true
        } else {
            false
        }
    }
}

impl<'forest> Iterator for Siblings<'forest> {
    type Item = (TreeId, &'forest Tree);

    fn next(&mut self) -> Option<Self::Item> {
        let (id, tree) = self.peek()?;
        self.next = tree.after(id);
        Some((id, tree))
    }
}
