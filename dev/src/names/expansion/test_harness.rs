//! rustc's `--test` harness: a `#[test]` function at module level gets a
//! descriptor constant beside it, and the crate root gets the `main` that
//! passes every descriptor, sorted by name, to `test::test_main_static`.
//! The original `test` crate runs them. The generated items name the
//! descriptors with private names, so they cannot collide with the crate's
//! own, and each module re-exports the descriptors of the modules it
//! declares, so the root reaches tests in private modules.
use crate::source::Missing;
use std::fmt::Write as _;

use crate::attribute::{self, Effect, Input as AttributeInput};
use crate::lexer::Kind;
use crate::syntax::configuration::BodyAttributeKind;
use crate::token_tree::TreeKind;

use super::builtins::{LineIndex, requested_name};
use super::{
    ExpandResult, FileId, HashMap, ItemKind, MacroId, ModuleId, NodeId, Offset, ROOT, Session,
    Site, Snapshot, Syntax, derives, load,
};

/// The name of the generated entry point.
pub(in crate::names) const HARNESS_MAIN: &str = "$main";

#[derive(Default)]
pub(super) struct Harness {
    // Functions under a direct `#[test]`, by item, with the attribute's
    // owner, until their module visits them.
    pending: HashMap<Site, NodeId>,
    tests: Vec<Test>,
    // Module declarations and one root item, where generated items attach.
    declarations: HashMap<Site, Snapshot>,
    anchor: Option<(Site, Snapshot)>,
}

struct Test {
    site: Site,
    owner: NodeId,
    module: ModuleId,
    lexical: Snapshot,
}

/// What `#[ignore]` and `#[should_panic]` ask of one test, as spelled.
#[derive(Default)]
struct Options<'a> {
    ignore: bool,
    ignore_message: Option<&'a str>,
    should_panic: ShouldPanic<'a>,
}

/// `#[should_panic]`, with the `expected` text as spelled when given.
#[derive(Default)]
enum ShouldPanic<'a> {
    #[default]
    No,
    Yes,
    Expected(&'a str),
}

impl<'a> ShouldPanic<'a> {
    fn new(expected: Option<&'a str>) -> Self {
        expected.map_or(Self::Yes, Self::Expected)
    }
}

struct Descriptor {
    name: String,
    item: String,
}

impl Harness {
    pub(super) fn item(
        &mut self,
        site: Site,
        module: ModuleId,
        lexical: Snapshot,
        kind: &ItemKind,
    ) {
        if matches!(kind, ItemKind::Module(..)) {
            self.declarations.insert(site, lexical);
        }
        if module == ROOT && self.anchor.is_none() {
            self.anchor = Some((site, lexical));
        }
        if let Some(owner) = self.pending.remove(&site) {
            self.tests.push(Test {
                site,
                owner,
                module,
                lexical,
            });
        }
    }
}

fn word(file: &load::File, token: crate::token_tree::TreeId) -> &str {
    let spelling = file
        .source
        .spelling(file.arena.forest.nodes[token as usize].span);
    spelling.strip_prefix("r#").unwrap_or(spelling)
}

fn string_literal<'a>(
    file: &'a load::File,
    range: &std::ops::Range<crate::token_tree::TreeId>,
) -> Option<&'a str> {
    if range.end - range.start != 1 {
        return None;
    }
    let token = &file.arena.forest.nodes[range.start as usize];
    matches!(token.kind, TreeKind::Leaf(Kind::String | Kind::RawString))
        .then(|| file.source.spelling(token.span))
}

fn next_cfg_attr_item(
    source: &crate::source::Source,
    args: &mut crate::token_tree::Siblings<'_>,
) -> Option<std::ops::Range<crate::token_tree::TreeId>> {
    let start = args.next_id();
    args.peek()?;
    let mut in_value = false;
    let mut after_colon_colon = false;
    let mut angles = 0usize;
    while let Some((_, tree)) = args.peek() {
        if tree.is(source, Kind::Punctuation, ",") && (!in_value || angles == 0) {
            break;
        }
        if matches!(tree.kind, TreeKind::Leaf(Kind::Punctuation)) {
            match source.spelling(tree.span) {
                "=" if !in_value => {
                    in_value = true;
                    after_colon_colon = false;
                }
                "::" if in_value => after_colon_colon = true,
                "<" if in_value && (after_colon_colon || angles != 0) => {
                    angles += 1;
                    after_colon_colon = false;
                }
                "<<" if in_value && (after_colon_colon || angles != 0) => {
                    angles += 2;
                    after_colon_colon = false;
                }
                ">" | ">=" if in_value && angles != 0 => {
                    angles -= 1;
                    after_colon_colon = false;
                }
                ">>" | ">>=" if in_value && angles != 0 => {
                    angles = angles.saturating_sub(2);
                    after_colon_colon = false;
                }
                _ => after_colon_colon = false,
            }
        } else {
            after_colon_colon = false;
        }
        args.next();
    }
    let end = args.next_id();
    args.eat(source, Kind::Punctuation, ",");
    Some(start..end)
}

fn apply_test_option<'a>(
    file: &'a load::File,
    path: std::ops::Range<crate::token_tree::TreeId>,
    input: AttributeInput,
    options: &mut Options<'a>,
) {
    if path.end - path.start != 1 {
        return;
    }
    let forest = &file.arena.forest;
    match (word(file, path.start), input) {
        ("ignore", AttributeInput::Word) => options.ignore = true,
        ("ignore", AttributeInput::Value(range)) => {
            options.ignore = true;
            options.ignore_message = string_literal(file, &range);
        }
        ("should_panic", AttributeInput::Word) => options.should_panic = ShouldPanic::Yes,
        ("should_panic", AttributeInput::Value(range)) => {
            options.should_panic = ShouldPanic::new(string_literal(file, &range));
        }
        ("should_panic", AttributeInput::Group(group)) => {
            let contents: Vec<_> = forest.group_contents(group).map(|(id, _)| id).collect();
            let trimmed = match contents.as_slice() {
                [rest @ .., last]
                    if forest.nodes[*last as usize].is(&file.source, Kind::Punctuation, ",") =>
                {
                    rest
                }
                other => other,
            };
            let expected = match trimmed {
                [name, equals, value]
                    if word(file, *name) == "expected"
                        && file.source.spelling(forest.nodes[*equals as usize].span) == "=" =>
                {
                    string_literal(file, &(*value..*value + 1))
                }
                _ => None,
            };
            options.should_panic = ShouldPanic::new(expected);
        }
        _ => {}
    }
}

fn collect_cfg_attr_options<'a>(
    file: &'a load::File,
    (span, style): (crate::source::Span, crate::token_tree::Style),
    tokens: crate::token_tree::Siblings<'_>,
    effects_end: u32,
    cursor: &mut u32,
    options: &mut Options<'a>,
) -> ExpandResult<()> {
    if *cursor >= effects_end {
        return Ok(());
    }
    let effect = *cursor;
    *cursor += 1;
    let row = &file.configuration.effects[effect as usize];
    let (path, input) = attribute::meta_syntax(&file.source, tokens, span, style)
        .map_err(|_| Missing("configured test attribute syntax"))?;
    match row.effect {
        Effect::Keep => apply_test_option(file, path, input, options),
        Effect::CfgAttr(true) => {
            let AttributeInput::Group(group) = input else {
                return Ok(());
            };
            let forest = &file.arena.forest;
            let mut args = forest.group_contents(group);
            for (_, tree) in args.by_ref() {
                if tree.is(&file.source, Kind::Punctuation, ",") {
                    break;
                }
            }
            while let Some(range) = next_cfg_attr_item(&file.source, &mut args) {
                if *cursor >= effects_end {
                    break;
                }
                collect_cfg_attr_options(
                    file,
                    (span, style),
                    forest.siblings(range),
                    effects_end,
                    cursor,
                    options,
                )?;
            }
        }
        Effect::Cfg(_) | Effect::CfgAttr(false) => {}
    }
    Ok(())
}

/// `#[ignore]`, `#[ignore = "why"]`, `#[should_panic]`,
/// `#[should_panic = "text"]` and `#[should_panic(expected = "text")]` on
/// the test's attribute owner, including attributes selected by `#[cfg_attr]`.
fn test_options(file: &load::File, effects: std::ops::Range<u32>) -> ExpandResult<Options<'_>> {
    let mut options = Options::default();
    let forest = &file.arena.forest;
    let mut cursor = effects.start;
    while cursor < effects.end {
        let row = &file.configuration.effects[cursor as usize];
        if row.parent.is_some() {
            cursor += 1;
            continue;
        }
        let capture = &file.arena.attributes[row.capture as usize];
        let Some(bracket) = capture.bracket else {
            cursor += 1;
            continue;
        };
        collect_cfg_attr_options(
            file,
            (capture.span, capture.style),
            forest.group_contents(bracket),
            effects.end,
            &mut cursor,
            &mut options,
        )?;
    }
    Ok(options)
}

impl Session<'_> {
    pub(super) fn start_test_harness(&mut self) {
        if self.harness.is_none() {
            return;
        }
        for index in 0..self.graph.modules.files.len() {
            self.index_harness_tests(FileId::new(index), 0);
        }
    }

    /// Record the functions under a direct `#[test]` among a file's body
    /// attributes from `start`.
    pub(super) fn index_harness_tests(&mut self, file_id: FileId, start: usize) {
        let Some(harness) = self.harness.as_deref_mut() else {
            return;
        };
        let file = self.graph.modules.file(file_id);
        for &(owner, attr) in &file.configuration.body_attributes[start..] {
            let BodyAttributeKind::WordPath { start, end, .. } = attr.kind else {
                continue;
            };
            if attr.unsafe_wrapped || end - start != 1 || word(file, start) != "test" {
                continue;
            }
            let Some(node) = file.unwrap(owner) else {
                continue;
            };
            if matches!(file.arena.node(node).kind, Syntax::Item(id, _)
                if matches!(file.arena.items.records[id.0 as usize].kind, ItemKind::Function { .. }))
            {
                harness.pending.insert(
                    Site {
                        file: file_id,
                        node,
                    },
                    owner,
                );
            }
        }
    }

    pub(super) fn record_harness_item(&mut self, site: Site, module: ModuleId) {
        if self.scope.local_scopes().next().is_some() {
            return;
        }
        let lexical = self.scope.snapshot();
        let Some(harness) = self.harness.as_deref_mut() else {
            return;
        };
        let file = self.graph.modules.file(site.file);
        let Syntax::Item(id, _) = file.arena.node(site.node).kind else {
            return;
        };
        harness.item(
            site,
            module,
            lexical,
            &file.arena.items.records[id.0 as usize].kind,
        );
    }

    /// Generate every descriptor, the re-exports that bring them to the
    /// crate root, and the harness `main`.
    pub(super) fn generate_test_harness(&mut self) -> ExpandResult<()> {
        let Some(harness) = self.harness.take() else {
            return Ok(());
        };
        let (anchor, anchor_lexical) = if let Some(item) = harness.anchor {
            item
        } else {
            // An empty crate, or one with all items disabled by cfg, still
            // needs the entry point that runs an empty descriptor list.
            let file = self.graph.modules.get(ROOT).file;
            let node = self
                .graph
                .modules
                .file(file)
                .expansion
                .as_ref()
                .ok_or(Missing("expanded crate root"))?
                .root;
            (Site { file, node }, self.scope.snapshot())
        };
        // Edition 2015 resolves root `::name::` paths through `extern crate`
        // declarations in the crate root, and does not accept `r#` raw identifiers.
        let edition_2015 = self.graph.edition() == crate::edition::Edition::E2015;
        let test_crate = if edition_2015 {
            "::$test_crate"
        } else {
            "::test"
        };
        let test_name = self.graph.names.intern("test");
        let selected = self
            .derive_macro(ROOT, anchor_lexical, &[test_name], false)
            .filter(|&id| self.expansion.is_test_attribute(id))
            .ok_or_else(|| {
                self.error(
                    anchor.file,
                    0,
                    "test harness requires the source prelude's test attribute",
                    None,
                )
            })?;
        let test_type = self.harness_test_type();
        let mut owners: HashMap<FileId, HashMap<NodeId, std::ops::Range<u32>>> = HashMap::default();
        let mut described = Vec::with_capacity(harness.tests.len());
        for (position, test) in harness.tests.iter().enumerate() {
            let effects = owners
                .entry(test.site.file)
                .or_insert_with(|| {
                    self.graph
                        .modules
                        .file(test.site.file)
                        .configuration
                        .owners
                        .iter()
                        .map(|row| (row.node, row.effects.clone()))
                        .collect()
                })
                .get(&test.owner)
                .cloned()
                .unwrap_or_default();
            described.push((
                self.describe_test(test, effects, test_type, test_crate, edition_2015)?,
                position,
            ));
        }
        described.sort_by(|(left, _), (right, _)| left.name.cmp(&right.name));
        let mut exports: HashMap<ModuleId, Vec<usize>> = HashMap::default();
        let mut entries = String::new();
        for (index, (descriptor, position)) in described.iter().enumerate() {
            let test = &harness.tests[*position];
            let item = descriptor.item.replace("$test ", &format!("$test{index} "));
            let original = self.graph.modules.file(test.site.file).span(test.site.node);
            self.parse_generated_items(
                (test.site, test.module, test.lexical),
                selected,
                original,
                derives::Implementation::with_private_names(item),
            )?;
            let mut module = test.module;
            while module != ROOT {
                exports.entry(module).or_default().push(index);
                module = self
                    .graph
                    .modules
                    .get(module)
                    .parent
                    .ok_or(Missing("enclosing test module"))?;
            }
            write!(entries, "&$test{index}, ").map_err(|_| Missing("harness entry spelling"))?;
        }
        let mut exported: Vec<_> = exports.into_iter().collect();
        exported.sort_by_key(|(module, _)| self.graph.modules.get(*module).depth);
        for (module, indices) in exported {
            self.export_tests(
                module,
                &indices,
                &harness.declarations,
                selected,
                edition_2015,
            )?;
        }
        let extern_test = if edition_2015 {
            "#[doc(hidden)]\n#[allow(unused_extern_crates)]\nextern crate core as $core_crate;\n\
             #[doc(hidden)]\n#[allow(unused_extern_crates)]\nextern crate test as $test_crate;\n"
        } else {
            ""
        };
        let text = format!(
            "{extern_test}#[doc(hidden)]\n#[allow(dead_code)]\npub fn {HARNESS_MAIN}() {{\n    \
             {test_crate}::test_main_static(&[{entries}])\n}}\n"
        );
        let original = self.graph.modules.file(anchor.file).span(anchor.node);
        if original.start == original.end {
            // Keep the empty file's EOF outside the generated span. Source
            // mapping must stop there instead of following its own origin.
            self.append(anchor.file, "\n", 0)?;
        }
        self.parse_generated_items(
            (anchor, ROOT, anchor_lexical),
            selected,
            original,
            derives::Implementation::with_private_names(text),
        )?;
        if harness.anchor.is_none() {
            // Item collection walks the module's children. With no source
            // item to attach to, include the generated main there directly.
            let generated = self
                .expansion
                .derived_items
                .remove(&anchor)
                .ok_or(Missing("generated test entry point"))?;
            let modules = &mut self.graph.modules;
            let root = &mut modules.records[ROOT.index()];
            let arena = &mut modules.files[anchor.file.index()].arena;
            let items = arena
                .children(root.items)
                .chain(generated)
                .collect::<Vec<_>>();
            root.items = arena.list(&items);
        }
        Ok(())
    }

    /// Re-export a module's descriptors in its parent.
    fn export_tests(
        &mut self,
        module: ModuleId,
        indices: &[usize],
        declarations: &HashMap<Site, Snapshot>,
        selected: MacroId,
        edition_2015: bool,
    ) -> ExpandResult<()> {
        let record = self.graph.modules.get(module);
        let parent = record.parent.ok_or(Missing("enclosing test module"))?;
        let site = record
            .declaration
            .ok_or(Missing("test module declaration"))?;
        let lexical = *declarations
            .get(&site)
            .ok_or(Missing("test module declaration scope"))?;
        let name = self.graph.names.get(record.name);
        let raw = if edition_2015 { "" } else { "r#" };
        let mut text = String::new();
        for index in indices {
            writeln!(
                text,
                "#[doc(hidden)]\n#[allow(unused_imports)]\npub(crate) use self::{raw}{name}::$test{index};"
            )
            .map_err(|_| Missing("harness re-export spelling"))?;
        }
        let original = self.graph.modules.file(site.file).span(site.node);
        self.parse_generated_items(
            (site, parent, lexical),
            selected,
            original,
            derives::Implementation::with_private_names(text),
        )
    }

    /// rustc's test type: from the folder that holds the crate root.
    fn harness_test_type(&self) -> &'static str {
        let root = self
            .graph
            .modules
            .file(FileId::new(0))
            .expansion
            .as_ref()
            .and_then(|file| file.requested.parent().map(std::path::Path::to_path_buf));
        match root.as_deref().and_then(std::path::Path::file_name) {
            Some(name) if name == "src" => "UnitTest",
            Some(name) if name == "tests" => "IntegrationTest",
            _ => "Unknown",
        }
    }

    fn describe_test(
        &mut self,
        test: &Test,
        effects: std::ops::Range<u32>,
        test_type: &str,
        test_crate: &str,
        edition_2015: bool,
    ) -> ExpandResult<Descriptor> {
        let file = self.graph.modules.file(test.site.file);
        let Syntax::Item(id, _) = file.arena.node(test.site.node).kind else {
            return Err(Missing("test function item").into());
        };
        let span = file.arena.items.records[id.0 as usize]
            .name
            .ok_or(Missing("test function name"))?;
        let start = self.harness_location(test.site.file, span.start)?;
        let end = self.harness_location(test.site.file, span.end)?;
        let file = self.graph.modules.file(test.site.file);
        let function = file.source.spelling(span);
        let function = function.strip_prefix("r#").unwrap_or(function).to_owned();
        let raw = if edition_2015 { "" } else { "r#" };
        let options = test_options(file, effects)?;
        let option_path = if edition_2015 {
            "::$core_crate::option::Option"
        } else {
            "::core::option::Option"
        };
        let ignore_message = options.ignore_message.map_or_else(
            || format!("{option_path}::None"),
            |reason| format!("{option_path}::Some({reason})"),
        );
        let should_panic = match options.should_panic {
            ShouldPanic::No => format!("{test_crate}::ShouldPanic::No"),
            ShouldPanic::Yes => format!("{test_crate}::ShouldPanic::Yes"),
            ShouldPanic::Expected(message) => {
                format!("{test_crate}::ShouldPanic::YesWithMessage({message})")
            }
        };
        let module_path = self.module_path(test.module)?;
        let name = match module_path.split_once("::") {
            Some((_, path)) => format!("{path}::{function}"),
            None => function.clone(),
        };
        let item = format!(
            "#[doc(hidden)]\n#[allow(dead_code, non_upper_case_globals)]\n\
             pub(crate) const $test : {test_crate}::TestDescAndFn = {test_crate}::TestDescAndFn {{\n    \
             desc: {test_crate}::TestDesc {{\n        name: {test_crate}::StaticTestName({name:?}),\n        \
             ignore: {ignore},\n        ignore_message: {ignore_message},\n        \
             source_file: {file:?},\n        start_line: {start_line},\n        \
             start_col: {start_col},\n        end_line: {end_line},\n        \
             end_col: {end_col},\n        compile_fail: false,\n        no_run: false,\n        \
             should_panic: {should_panic},\n        test_type: {test_crate}::TestType::{test_type},\n    \
             }},\n    testfn: {test_crate}::StaticTestFn(|| {test_crate}::assert_test_result({raw}{function}())),\n}};\n",
            ignore = options.ignore,
            file = start.0,
            start_line = start.1,
            start_col = start.2,
            end_line = end.1,
            end_col = end.2,
        );
        Ok(Descriptor { name, item })
    }

    /// The physical file name, line and column of `offset`, as `file!()`,
    /// `line!()` and `column!()` report them.
    fn harness_location(
        &mut self,
        file: FileId,
        offset: Offset,
    ) -> ExpandResult<(String, u32, u32)> {
        let (physical, offset) = self.expansion.outer_call_site(file, offset);
        let unit = self.graph.modules.file(physical);
        let metadata = unit.expansion.as_ref().ok_or(Missing("expansion state"))?;
        let source = unit.source.spelling(crate::source::Span {
            start: 0,
            end: metadata.physical_end,
        });
        let index = self
            .line_indices
            .entry(metadata.physical_file(physical))
            .or_insert_with(|| LineIndex::new(source));
        let (line, column) = index.at(offset.min(metadata.physical_end))?;
        Ok((requested_name(&metadata.requested), line, column))
    }
}
