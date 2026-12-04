//! Attribute and derive entries on items.
//!
//! - An attribute macro replaces its item: the item is retired, and the
//!   macro's output takes its place in the same item list and is expanded
//!   next. Later attributes reach the output only as the macro returns them.
//! - A procedural derive keeps its item. Each member's output follows it,
//!   and the member's helper attributes become inert inside the item.
use super::{
    super::{
        Body, Engine, Error, ExpansionId, FileId, NodeId, NodeKey, Sources, State, Visit, Work,
    },
    Helper, Request,
    items::{self, Form},
};
use crate::{
    expand::{procedural::EntryKind, stream::Stream},
    lex::token::Token,
    resolve::unit::{Unit, retirement::Observer},
    syntax::{
        ast::{Kind, MacroContext},
        attribute::Style,
        item::ItemContext,
        token_tree::Span,
    },
};

/// The most helper names one compilation registers.
const MAX_HELPERS: usize = 1 << 20;

/// Retiring a replaced item needs no receipt: the item never reaches a
/// later phase.
struct Retire;
impl Observer for Retire {
    type Output = ();
    fn charge(&mut self, _steps: usize, _bytes: usize) -> Result<(), Error> {
        Ok(())
    }
    fn enter(
        &mut self,
        _unit: &Unit,
        _node: NodeId,
        _edge: Option<(NodeId, usize)>,
    ) -> Result<(), Error> {
        Ok(())
    }
    fn leave(&mut self) {}
    fn finish(self) -> Result<(), Error> {
        Ok(())
    }
}

impl<S: Sources> Engine<'_, S> {
    /// Run an attribute macro on its item and put its output in the item's
    /// place.
    pub(in crate::resolve::expansion) fn expand_procedural_attribute(
        &mut self,
        index: usize,
        definition: usize,
    ) -> Result<(), Error> {
        let call = &self.calls[index];
        super::super::decorated_calls::validate(
            &self.loader.package,
            &self.paths.state.facts,
            call,
        )?;
        let (visit, file, effect, call_offset) =
            (call.visit, call.file, call.capture as usize, call.offset);
        let unit = self.loader.package.unit(file);
        let attribute = unit.configured.effects[effect].attribute.attribute;
        if attribute.style != Style::Outer {
            return Err(call.diagnostic("an attribute macro must be an outer attribute"));
        }
        if attribute.unsafe_wrapper {
            return Err(call.diagnostic("an attribute macro is not an unsafe attribute"));
        }
        if !matches!(
            unit.configured.ast.node(item_node(unit, visit.node)).kind,
            Kind::Item(_)
        ) {
            return Err(call.diagnostic("an attribute macro applies only to an item"));
        }
        let input = self.procedural_item(file, visit.node, effect, Form::Attribute)?;
        let arguments = items::arguments(
            &self.loader.package,
            &self.procedural_items.get_or_insert_default().recorded,
            file,
            effect,
        )?;
        let context = self.derive_invocation(index, definition, visit.introduction)?;
        let call_site = self.loader.package.syntax_context(file, call_offset)?;
        let stream = self.run_entry(&Request {
            file,
            call_site,
            original: attribute.span,
            definition,
            context,
            input: &input,
            attribute: Some(&arguments),
        })?;
        let root = self.append_procedural(file, visit.items, &stream, attribute.span, context)?;
        self.loader.package.units[file.0 as usize]
            .remove_function_owner_with(visit.node, Retire)?;
        self.procedural_items
            .get_or_insert_default()
            .replaced
            .push((
                NodeKey {
                    file,
                    node: visit.node,
                },
                root,
            ));
        self.calls[index].selected = Some(definition);
        self.calls[index].state = State::InProgress;
        self.visit_procedural_output(index, root, context)?;
        self.completed(index)?;
        self.calls[index].state = State::Removed;
        Ok(())
    }

    /// Run a derive list's procedural members, in order, on the configured
    /// item; each output's root and its invocation.
    pub(in crate::resolve::expansion) fn expand_procedural_derives(
        &mut self,
        index: usize,
        members: &[(usize, usize)],
        (effect, parent): (usize, ExpansionId),
    ) -> Result<Vec<(NodeId, ExpansionId)>, Error> {
        if members.is_empty() {
            return Ok(Vec::new());
        }
        let call = &self.calls[index];
        let (visit, file) = (call.visit, call.file);
        let call_site = self.loader.package.syntax_context(file, call.offset)?;
        let original = self.loader.package.unit(file).configured.effects[effect]
            .attribute
            .attribute
            .span;
        let input = self.procedural_item(file, visit.node, effect, Form::Derive)?;
        let mut roots = Vec::with_capacity(members.len());
        for &(child, definition) in members {
            let context = self.derive_invocation(child, definition, parent)?;
            let stream = self.run_entry(&Request {
                file,
                call_site,
                original,
                definition,
                context,
                input: &input,
                attribute: None,
            })?;
            let root = self.append_procedural(file, visit.items, &stream, original, context)?;
            self.register_helpers(file, visit.node, definition)?;
            roots.push((root, context));
        }
        Ok(roots)
    }

    /// Visit a procedural derive's outputs; the owner is visited after them.
    pub(in crate::resolve::expansion) fn visit_procedural_derives(
        &mut self,
        index: usize,
        roots: &[(NodeId, ExpansionId)],
    ) -> Result<(), Error> {
        for &(root, context) in roots {
            self.visit_procedural_output(index, root, context)?;
        }
        Ok(())
    }

    /// Whether `name` is a helper attribute of a derive on an item that holds `node`.
    pub(in crate::resolve::expansion) fn derive_helper(
        &self,
        file: FileId,
        node: NodeId,
        name: &str,
    ) -> bool {
        let Some(items) = self.procedural_items.as_deref() else {
            return false;
        };
        if items.helpers.is_empty() {
            return false;
        }
        let span = self
            .loader
            .package
            .unit(file)
            .configured
            .ast
            .node(node)
            .span;
        items.helpers.iter().any(|helper| {
            helper.file == file
                && *helper.name == *name
                && helper.span.start <= span.start
                && span.end <= helper.span.end
        })
    }

    /// The owners an attribute macro replaced, each with its output's root.
    pub(in crate::resolve::expansion) fn procedural_outputs(
        &self,
    ) -> impl Iterator<Item = (NodeKey, NodeId)> + '_ {
        self.procedural_items
            .as_deref()
            .into_iter()
            .flat_map(|items| items.replaced.iter().copied())
    }

    fn procedural_item(
        &mut self,
        file: FileId,
        owner: NodeId,
        skip: usize,
        form: Form,
    ) -> Result<Vec<Token>, Error> {
        items::item(&items::Request {
            package: &self.loader.package,
            recorded: &self.procedural_items.get_or_insert_default().recorded,
            file,
            owner,
            skip,
            form,
        })
    }

    /// Parse an entry's output as items of `list`, append it to the file and
    /// mark it as the invocation `context` generated.
    fn append_procedural(
        &mut self,
        file: FileId,
        list: ItemContext,
        stream: &Stream,
        original: Span,
        context: ExpansionId,
    ) -> Result<NodeId, Error> {
        let configured =
            self.configured_output(file, MacroContext::Items(list), stream, original, true)?;
        let (span, root) = self.loader.package.units[file.0 as usize]
            .append_derived(&stream.source, configured, &stream.origins)
            .map_err(|failure| Error::at(file, failure.offset, failure.message))?;
        self.record_procedural_input(file, span.start, stream)
            .map_err(|message| Error::at(file, original.start, message))?;
        let invocation = self
            .invocations
            .iter_mut()
            .rev()
            .find(|invocation| invocation.context == context)
            .ok_or_else(|| {
                Error::at(
                    file,
                    original.start,
                    "procedural output lost its invocation",
                )
            })?;
        invocation.generated = span;
        invocation.parser_calls = 1;
        Ok(root)
    }

    fn visit_procedural_output(
        &mut self,
        index: usize,
        root: NodeId,
        context: ExpansionId,
    ) -> Result<(), Error> {
        let call = &self.calls[index];
        let (visit, scope) = (call.visit, call.scope);
        let tail = self.lint_call_tail(index)?;
        self.work.push(Work::Restore(self.head));
        self.head = scope;
        self.push_visit_with_tail(
            Visit {
                node: root,
                owner: None,
                introduction: context,
                depth: visit.depth + 1,
                ..visit
            },
            tail,
        )?;
        self.scan()
    }

    fn register_helpers(
        &mut self,
        file: FileId,
        owner: NodeId,
        definition: usize,
    ) -> Result<(), Error> {
        let Body::Procedural { krate, entry, .. } = self.definitions[definition].body else {
            return Ok(());
        };
        let declared = self
            .config
            .procedural_crates()
            .get(krate)
            .and_then(|named| named.interface.entries.get(entry))
            .ok_or_else(|| Error::at(file, 0, "procedural derive lost its entry"))?;
        let EntryKind::Derive { helpers } = &declared.kind else {
            return Ok(());
        };
        let span = self
            .loader
            .package
            .unit(file)
            .configured
            .ast
            .node(owner)
            .span;
        let items = self.procedural_items.get_or_insert_default();
        for helper in helpers {
            if items.helpers.len() >= MAX_HELPERS {
                return Err(Error::at(
                    file,
                    span.start,
                    "derive helper attributes exceed their budget",
                ));
            }
            items.helpers.push(Helper {
                file,
                span,
                name: helper.as_str().into(),
            });
        }
        Ok(())
    }
}

/// The item under an attributed node.
fn item_node(unit: &Unit, mut node: NodeId) -> NodeId {
    while let Kind::Attributed { value, .. } = unit.configured.ast.node(node).kind {
        node = value;
    }
    node
}
