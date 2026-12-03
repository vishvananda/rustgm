//! `#[proc_macro]`, `#[proc_macro_attribute]` and `#[proc_macro_derive]`.
//!
//! They are inert in the session's procedural-macro crate, where they name
//! its host's entries, and an error in every other crate, as in rustc.
use super::super::{Engine, Error, Report, Sources, Visit};
use crate::{
    expand::procedural::{Entry, EntryKind, Location},
    lex::token::Punctuation,
    resolve::{package::ModuleId, unit::NodeKey},
    syntax::{
        ast::Kind,
        attribute::{Attribute, Input},
        item::{ItemKind, Visibility},
        token_tree::{Delimiter, Forest, TreeKind, TreeRange},
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Word {
    Bang,
    Attribute,
    Derive,
}
impl Word {
    fn named(name: &str) -> Option<Self> {
        Some(match name {
            "proc_macro" => Self::Bang,
            "proc_macro_attribute" => Self::Attribute,
            "proc_macro_derive" => Self::Derive,
            _ => return None,
        })
    }
}

/// What [`Engine::procedural_attribute`] made of an attribute.
pub(in crate::resolve::expansion) enum Claim {
    /// Not a procedural-macro attribute.
    Other,
    /// A procedural-macro attribute the engine already keeps.
    Seen,
    /// A new entry attribute.
    New(Candidate),
}

/// One procedural-macro attribute, kept for validation after expansion.
#[derive(Clone, Copy)]
pub(crate) struct Candidate {
    owner: NodeKey,
    module: ModuleId,
    effect: usize,
    word: Word,
}

impl<S: Sources> Engine<'_, S> {
    /// A procedural-macro attribute of the procedural-macro crate, which the
    /// caller keeps; an error anywhere else. Other attributes are not this
    /// module's, and an attribute seen again is kept once.
    pub(in crate::resolve::expansion) fn procedural_attribute(
        &self,
        visit: Visit,
        owner: NodeKey,
        effect: usize,
        name: Option<&str>,
    ) -> Result<Claim, Error> {
        let Some(word) = name.and_then(Word::named) else {
            return Ok(Claim::Other);
        };
        let package = &self.loader.package;
        if !package.crate_config(self.config, owner.file).1.proc_macro() {
            let unit = package.unit(owner.file);
            let start = unit.configured.effects[effect]
                .attribute
                .attribute
                .span
                .start;
            let message = match word {
                Word::Bang => {
                    "the `#[proc_macro]` attribute is only usable with crates of the `proc-macro` crate type"
                }
                Word::Attribute => {
                    "the `#[proc_macro_attribute]` attribute is only usable with crates of the `proc-macro` crate type"
                }
                Word::Derive => {
                    "the `#[proc_macro_derive]` attribute is only usable with crates of the `proc-macro` crate type"
                }
            };
            return Err(Error::at(owner.file, start, message));
        }
        if self
            .procedural
            .iter()
            .any(|seen| seen.owner == owner && seen.effect == effect)
        {
            return Ok(Claim::Seen);
        }
        if self.procedural.len() >= crate::expand::procedural::interface::MAX_ENTRIES {
            return Err(Error::at(
                owner.file,
                0,
                "procedural-macro crate has too many entries",
            ));
        }
        Ok(Claim::New(Candidate {
            owner,
            module: visit.module,
            effect,
            word,
        }))
    }
}

fn siblings(forest: &Forest, range: TreeRange) -> impl Iterator<Item = u32> + '_ {
    std::iter::successors(
        Some(range.start).filter(|&index| index < range.end),
        move |&index| Some(forest.after(index)).filter(|&next| next < range.end),
    )
}

fn parenthesized(forest: &Forest, index: u32) -> Option<TreeRange> {
    matches!(
        forest.tree(index)?.kind,
        TreeKind::Group {
            delimiter: Delimiter::Parenthesis,
            ..
        }
    )
    .then(|| forest.children(index))
    .flatten()
}

/// Names separated by commas, with an optional trailing comma.
fn names(forest: &Forest, source: &str, range: TreeRange) -> Option<Vec<String>> {
    let mut names = Vec::new();
    let mut expect_name = true;
    for index in siblings(forest, range) {
        if expect_name {
            names.push(forest.name(source, index)?.to_owned());
        } else if !forest.punctuation(index, Punctuation::Comma) {
            return None;
        }
        expect_name = !expect_name;
    }
    Some(names)
}

/// `Trait` and `attributes(a, b)` from `#[proc_macro_derive(Trait, attributes(a, b))]`.
fn derive_input(
    forest: &Forest,
    source: &str,
    attribute: Attribute,
) -> Option<(String, Vec<String>)> {
    let Input::Delimited(group) = attribute.input else {
        return None;
    };
    let mut children = siblings(forest, parenthesized(forest, group)?);
    let name = forest.name(source, children.next()?)?.to_owned();
    let mut helpers = Vec::new();
    if let Some(comma) = children.next() {
        if !forest.punctuation(comma, Punctuation::Comma) {
            return None;
        }
        if let Some(word) = children.next() {
            if forest.name(source, word) != Some("attributes") {
                return None;
            }
            helpers = names(forest, source, parenthesized(forest, children.next()?)?)?;
            if let Some(trailing) = children.next()
                && !forest.punctuation(trailing, Punctuation::Comma)
            {
                return None;
            }
        }
    }
    children.next().is_none().then_some((name, helpers))
}

impl Report {
    /// The procedural-macro crate's entries, in definition order, after
    /// rustc's checks of their items.
    ///
    /// # Errors
    /// Rejects an entry that is not a public function of the crate root, and a
    /// malformed derive attribute.
    pub fn procedural_entries(&self) -> Result<Vec<Entry>, Error> {
        let package = &self.package;
        let mut entries = Vec::with_capacity(self.procedural.len());
        for candidate in &self.procedural {
            let unit = package.unit(candidate.owner.file);
            let retained = &unit.configured.effects[candidate.effect];
            let attribute = retained.attribute.attribute;
            let at = |message| Error::at(candidate.owner.file, attribute.span.start, message);
            let module = &package.modules[candidate.module.0 as usize];
            if !package.owns_crate_root(NodeKey {
                file: module.file,
                node: module.root,
            }) {
                return Err(at(match candidate.word {
                    Word::Bang => {
                        "functions tagged with `#[proc_macro]` must currently reside in the root of the crate"
                    }
                    Word::Attribute => {
                        "functions tagged with `#[proc_macro_attribute]` must currently reside in the root of the crate"
                    }
                    Word::Derive => {
                        "functions tagged with `#[proc_macro_derive]` must currently reside in the root of the crate"
                    }
                }));
            }
            let mut node = candidate.owner.node;
            while let Kind::Attributed { value, .. } = unit.configured.ast.node(node).kind {
                node = value;
            }
            let item = match unit.configured.ast.node(node).kind {
                Kind::Item(index) => Some(unit.configured.ast.items[index as usize]),
                _ => None,
            };
            let Some((Visibility::Public, Some(span))) = item
                .filter(|item| matches!(item.kind, ItemKind::Function { .. }))
                .map(|item| (item.visibility, item.name))
            else {
                return Err(at(match item.map(|item| item.kind) {
                    Some(ItemKind::Function { .. }) => match candidate.word {
                        Word::Bang => "functions tagged with `#[proc_macro]` must be `pub`",
                        Word::Attribute => {
                            "functions tagged with `#[proc_macro_attribute]` must be `pub`"
                        }
                        Word::Derive => {
                            "functions tagged with `#[proc_macro_derive]` must be `pub`"
                        }
                    },
                    _ => candidate_misuse(candidate.word),
                }));
            };
            let source = unit.source.text();
            let function = source
                .get(span.start as usize..span.end as usize)
                .ok_or_else(|| at("procedural-macro entry name is outside its source"))?;
            let plain = function.strip_prefix("r#").unwrap_or(function);
            let forest = &unit.configured.ast.attributes[retained.capture as usize].forest;
            let (kind, name) = match candidate.word {
                Word::Bang if attribute.input == Input::Empty => {
                    (EntryKind::Bang, plain.to_owned())
                }
                Word::Attribute if attribute.input == Input::Empty => {
                    (EntryKind::Attribute, plain.to_owned())
                }
                Word::Derive => {
                    let (name, helpers) = derive_input(forest, source, attribute)
                        .ok_or_else(|| at("malformed `proc_macro_derive` attribute input"))?;
                    (EntryKind::Derive { helpers }, name)
                }
                Word::Bang | Word::Attribute => {
                    return Err(at(match candidate.word {
                        Word::Bang => "malformed `proc_macro` attribute input",
                        _ => "malformed `proc_macro_attribute` attribute input",
                    }));
                }
            };
            let position = unit.source.position(span.start).ok();
            entries.push(Entry {
                kind,
                name,
                function: function.to_owned(),
                location: Location {
                    path: package.file_paths[candidate.owner.file.0 as usize]
                        .display()
                        .to_string(),
                    line: position.map_or(0, |position| position.line),
                    column: position.map_or(0, |position| position.column),
                },
            });
        }
        Ok(entries)
    }
}

const fn candidate_misuse(word: Word) -> &'static str {
    match word {
        Word::Bang => "the `#[proc_macro]` attribute may only be used on bare functions",
        Word::Attribute => {
            "the `#[proc_macro_attribute]` attribute may only be used on bare functions"
        }
        Word::Derive => "the `#[proc_macro_derive]` attribute may only be used on bare functions",
    }
}
