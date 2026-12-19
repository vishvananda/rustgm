use std::num::NonZeroU32;

use crate::cfg::Options;
use crate::lexer::Kind;
use crate::source::{Diagnostic, Offset, Source, Span};
use crate::syntax::configuration::{Configuration, configure};
use crate::syntax::items::{
    ExternQualifier, FunctionQualifiers, Item, ItemId, ItemKind, Modifier, ModifierId, Safety,
    Shape, UseTree, Variant, Visibility,
};
use crate::syntax::{Arena, Children, NodeId, Syntax};
use crate::token_tree::Style;

use super::attributes::{Attributes, OwnerStart};
use super::{ItemError, ItemOwner, MacroEvent, MacroSite, Parser, Result};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Owner {
    Free,
    // A captured declaration has no item-list owner until it is installed.
    Fragment,
    Trait,
    Impl,
    External,
}

impl From<ItemOwner> for Owner {
    fn from(owner: ItemOwner) -> Self {
        match owner {
            ItemOwner::Free => Self::Free,
            ItemOwner::Trait => Self::Trait,
            ItemOwner::Impl => Self::Impl,
            ItemOwner::External => Self::External,
        }
    }
}

fn owner_permits(owner: Owner, kind: &ItemKind) -> bool {
    match owner {
        Owner::Free | Owner::Fragment => true,
        Owner::Trait | Owner::Impl => matches!(
            kind,
            ItemKind::Function { .. }
                | ItemKind::Const(..)
                | ItemKind::TypeAlias(..)
                | ItemKind::MacroInvocation(_)
        ),
        Owner::External => matches!(
            kind,
            ItemKind::Function { .. }
                | ItemKind::Static { .. }
                | ItemKind::ForeignType(_)
                | ItemKind::MacroInvocation(_)
        ),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReceiverKind {
    None,
    Value,
    Reference,
}

pub(crate) fn parse_crate(
    source: &Source,
    options: &Options,
) -> Result<(Arena, NodeId, Configuration)> {
    parse_configured(source, options, false, None, None)
}

pub(crate) fn parse_named_crate(
    source: &Source,
    options: &Options,
) -> Result<(Arena, NodeId, Configuration)> {
    parse_configured(source, options, true, None, None)
}

pub(crate) fn parse_macro_crate(
    source: &Source,
    options: &Options,
) -> Result<(Arena, Configuration, Vec<MacroEvent>)> {
    let mut events = Vec::new();
    let (arena, _, configuration) =
        parse_configured(source, options, false, Some(&mut events), None)?;
    Ok((arena, configuration, events))
}

pub(crate) fn parse_expanding_crate(
    source: &Source,
    options: &Options,
    inherited_atomic: bool,
) -> Result<(Arena, NodeId, Configuration, Vec<MacroEvent>)> {
    let mut events = Vec::new();
    let (arena, root, configuration) = parse_configured(
        source,
        options,
        true,
        Some(&mut events),
        Some(inherited_atomic),
    )?;
    Ok((arena, root, configuration, events))
}

fn parse_configured(
    source: &Source,
    options: &Options,
    retain_name_attributes: bool,
    events: Option<&mut Vec<MacroEvent>>,
    inherited_atomic: Option<bool>,
) -> Result<(Arena, NodeId, Configuration)> {
    let mut parser = Parser::<true>::new(source);
    parser.definitions = Some(Vec::new());
    parser.macro_events = events.as_ref().map(|_| Vec::new());
    parser.procedural_items = options.parsing.procedural_items;
    parser.arena.at_bindings = retain_name_attributes.then(Vec::new);
    let owner = parser.owner_start();
    let attrs = parser.attributes(Style::Inner)?;
    let items = parser.item_list(Owner::Free, "")?;
    let root = parser.push(0, Syntax::Crate(items));
    let root = parser.attach(root, owner, attrs, Some(0))?;
    let Parser {
        mut arena,
        attachments,
        deferred,
        definitions,
        scratch,
        macro_events,
        ..
    } = parser;
    drop(scratch);
    let expansion = inherited_atomic.map(|atomic| crate::cfg::ExpansionFacts {
        atomic: atomic || root_has_atomic_feature(source, &arena, root),
        allowance: None,
        captured: None,
    });
    let configuration = configure(
        source,
        options,
        &mut arena,
        &attachments,
        &deferred,
        retain_name_attributes,
        expansion,
    )?;
    check_kept_definitions(definitions, &configuration)?;
    if let Some(events) = events {
        *events = macro_events.ok_or(Diagnostic {
            offset: 0,
            message: "missing crate macro events",
        })?;
    }
    Ok((arena, root, configuration))
}

/// Report the first deferred definition error of an item that configuration
/// keeps. As in rustc, a disabled item is never validated.
pub(super) fn check_kept_definitions(
    definitions: Option<Vec<(NodeId, Diagnostic)>>,
    configuration: &Configuration,
) -> Result<()> {
    match definitions
        .into_iter()
        .flatten()
        .find(|&(node, _)| configuration.is_active(node))
    {
        Some((_, diagnostic)) => Err(diagnostic),
        None => Ok(()),
    }
}

fn root_has_atomic_feature(source: &Source, arena: &Arena, root: NodeId) -> bool {
    let Syntax::Attributed(first, end, _) = arena.node(root).kind else {
        return false;
    };
    arena.attributes[first as usize..end as usize]
        .iter()
        .any(|attr| {
            let Some(bracket) = attr.bracket else {
                return false;
            };
            let mut args = arena.forest.group_contents(bracket);
            args.next()
                .is_some_and(|(_, token)| source.spelling(token.span) == "feature")
                && args
                    .next()
                    .is_some_and(|(group, _)| has_atomic_feature(source, &arena.forest, group))
        })
}

pub(crate) fn has_atomic_feature(
    source: &Source,
    forest: &crate::token_tree::Forest,
    group: u32,
) -> bool {
    use crate::token_tree::{Delimiter, TreeKind};
    matches!(
        forest.nodes[group as usize].kind,
        TreeKind::Group(Delimiter::Paren)
    ) && forest
        .group_contents(group)
        .any(|(_, token)| source.spelling(token.span) == "cfg_target_has_atomic")
}

impl<const CRATE_MODE: bool, const CLASSIFIED: bool> Parser<'_, CRATE_MODE, CLASSIFIED> {
    pub(super) fn starts_static_closure(&mut self) -> Result<bool> {
        Ok(matches!(self.next_text()?, "|" | "||" | "move"))
    }

    pub(super) fn starts_item(&mut self, spelling: &str) -> Result<bool> {
        if !CRATE_MODE {
            return Ok(false);
        }
        Ok(match spelling {
            "fn" | "extern" | "pub" | "struct" | "enum" | "mod" | "impl" | "trait" | "type"
            | "use" | "final" | "macro" => true,
            "static" => !self.starts_static_closure()?,
            "union" => self
                .cursor
                .peek_next()?
                .is_some_and(|next| self.name(next.token)),
            "auto" => self.next_text()? == "trait",
            "macro_rules" => self.next_text()? == "!",
            "const" => !matches!(self.next_text()?, "{" | "|" | "||" | "move"),
            "unsafe" => self.next_text()? != "{",
            "async" => matches!(self.next_text()?, "fn" | "unsafe" | "safe" | "extern"),
            "safe" => matches!(self.next_text()?, "fn" | "extern" | "static"),
            "default" => matches!(
                self.next_text()?,
                "fn" | "const" | "async" | "unsafe" | "safe" | "extern" | "impl" | "type"
            ),
            _ => {
                CLASSIFIED
                    && matches!(
                        self.opaque_kind()?,
                        Some(super::FragmentKind::Item | super::FragmentKind::Vis)
                    )
            }
        })
    }

    pub(super) fn item_list(&mut self, owner: Owner, close: &str) -> Result<Children> {
        let mark = self.scratch.len();
        while self.text()? != close {
            let start = self.owner_start();
            let attrs = self.attributes(Style::Outer)?;
            let item = self.attributed_item(owner, start, attrs)?;
            self.scratch.push(item);
        }
        Ok(self.list(mark))
    }

    fn item_body(&mut self, owner: Owner) -> Result<(Children, Attributes)> {
        self.expect("{")?;
        let inner = self.attributes(Style::Inner)?;
        self.macro_event(MacroEvent::EnterScope);
        let items = self.item_list(owner, "}")?;
        self.expect("}")?;
        self.macro_event(MacroEvent::ExitScope);
        Ok((items, inner))
    }

    pub(super) fn attributed_item(
        &mut self,
        owner: Owner,
        start: OwnerStart,
        attrs: Attributes,
    ) -> Result<NodeId> {
        let entry = if !self.procedural_items || attrs.is_empty() {
            None
        } else {
            self.macro_events.as_mut().map(|events| {
                let index = events.len();
                events.push(MacroEvent::EnterScope);
                index
            })
        };
        let item = self.nested(|parser| parser.item_inner(owner, attrs))?;
        let node = self.attach(item, start, attrs, None)?;
        if let Some(index) = entry {
            let events = self.required_events()?;
            events[index] = MacroEvent::EnterAttributed(
                node,
                match owner {
                    Owner::Free | Owner::Fragment => ItemOwner::Free,
                    Owner::Trait => ItemOwner::Trait,
                    Owner::Impl => ItemOwner::Impl,
                    Owner::External => ItemOwner::External,
                },
            );
            events.push(MacroEvent::ExitAttributed(NodeId::new(start.first_node)));
        }
        Ok(node)
    }

    fn item_inner(&mut self, owner: Owner, attrs: Attributes) -> Result<NodeId> {
        if CLASSIFIED
            && self.opaque_kind()? == Some(super::FragmentKind::Item)
            && let Some(node) = self.install_opaque(super::FragmentKind::Item)?
        {
            self.place_fragment_item(owner, node)?;
            return Ok(node);
        }
        let attachment = self.owner_start();
        let previous_macros = self.macro_definitions;
        let start = self.offset()?;
        if self.peek()?.is_none() {
            return Err(self.error("expected item")?);
        }
        let visibility = self.visibility(false)?;
        // Both a restricted trait and an impl of a tuple can begin with `impl (`.
        let after_impl = self.text()? == "impl" && self.next_text()? == "(";
        if after_impl {
            self.take()?;
        }
        let restriction = after_impl
            && (self.next_text()? == "in"
                || matches!(self.next_text()?, "self" | "super" | "crate")
                    && self.third_text()? == ")");
        let impl_started = after_impl && !restriction;
        let modifier = if restriction {
            Some(Modifier::ImplRestriction(self.restriction_path()?))
        } else {
            match self.text()? {
                "final" => Some(Modifier::Final(self.take()?)),
                "default" if self.next_text()? != "!" && self.next_text()? != "::" => {
                    Some(Modifier::Default(self.take()?))
                }
                _ => None,
            }
        };

        let qualifiers = if impl_started {
            FunctionQualifiers::default()
        } else {
            self.item_qualifiers()?
        };
        let auto = self.text()? == "auto" && self.next_text()? == "trait";
        if auto {
            self.take()?;
        }

        let mut generics = Children::default();
        let mut where_clause = Children::default();
        let mut name = None;
        let mut inner = None;
        let mut module_event = None;
        let mut function_entry = None;
        let kind = match if impl_started { "impl" } else { self.text()? } {
            "fn" => {
                self.take()?;
                name = Some(self.identifier()?);
                generics = self.generic_parameters()?;
                self.expect("(")?;
                let parameters =
                    self.parameters(|parser, first| parser.function_parameter(first, owner))?;
                let result = self.return_type()?;
                where_clause = self.where_clause()?;
                let body = if self.eat(";")? {
                    None
                } else {
                    function_entry = self.macro_events.as_ref().map(Vec::len);
                    Some(self.plain_block()?)
                };
                if body.is_some()
                    || owner != Owner::Free
                    || !self.has_word_attribute(attrs, "rustc_intrinsic")
                {
                    self.check_definition(owner, body.is_some())?;
                }
                ItemKind::Function {
                    qualifiers: FunctionQualifiers {
                        associated: matches!(owner, Owner::Trait | Owner::Impl),
                        ..qualifiers
                    },
                    parameters,
                    result,
                    body,
                }
            }
            "crate" if qualifiers.external() => {
                self.take()?;
                name = Some(if self.text()? == "self" {
                    self.take()?
                } else {
                    self.identifier()?
                });
                let alias = self.alias()?;
                self.expect(";")?;
                ItemKind::ExternCrate(alias)
            }
            "{" if qualifiers.external() => {
                let (items, attrs) = self.item_body(Owner::External)?;
                inner = Some(attrs);
                ItemKind::ExternBlock(qualifiers.is_unsafe(), qualifiers.abi(), items)
            }
            "struct" => {
                self.take()?;
                name = Some(self.identifier()?);
                generics = self.generic_parameters()?;
                let (shape, fields) = if self.text()? == "(" {
                    let result = self.fields()?;
                    where_clause = self.where_clause()?;
                    self.expect(";")?;
                    result
                } else {
                    where_clause = self.where_clause()?;
                    let result = self.fields()?;
                    if matches!(result.0, Shape::Unit) {
                        self.expect(";")?;
                    }
                    result
                };
                ItemKind::Struct(shape, fields)
            }
            "enum" => {
                self.take()?;
                name = Some(self.identifier()?);
                generics = self.generic_parameters()?;
                where_clause = self.where_clause()?;
                self.expect("{")?;
                ItemKind::Enum(self.comma_list("}", None, Self::variant)?)
            }
            "union" if self.next_text()? != "!" && self.next_text()? != "::" => {
                self.take()?;
                name = Some(self.identifier()?);
                generics = self.generic_parameters()?;
                where_clause = self.where_clause()?;
                self.expect("{")?;
                ItemKind::Union(self.comma_list("}", None, |parser| parser.field(true))?)
            }
            "trait" => {
                self.take()?;
                name = Some(self.identifier()?);
                generics = self.generic_parameters()?;
                if self.eat("=")? {
                    if auto || qualifiers.is_unsafe() {
                        return Err(Diagnostic {
                            offset: start,
                            message: "trait aliases cannot be unsafe or auto",
                        });
                    }
                    let bounds = self.bounds()?;
                    where_clause = self.where_clause()?;
                    self.expect(";")?;
                    ItemKind::TraitAlias(bounds)
                } else {
                    let bounds = if self.eat(":")? {
                        self.bounds()?
                    } else {
                        Children::default()
                    };
                    where_clause = self.where_clause()?;
                    let (items, attrs) = self.item_body(Owner::Trait)?;
                    inner = Some(attrs);
                    ItemKind::Trait {
                        constant: qualifiers.constant,
                        unsafe_: qualifiers.is_unsafe(),
                        auto,
                        bounds,
                        items,
                    }
                }
            }
            "impl" => {
                if !impl_started {
                    self.take()?;
                }
                if self.starts_impl_generics()? {
                    generics = self.generic_parameters()?;
                }
                let negative = self.text()? == "!" && !matches!(self.next_text()?, "{" | "where");
                if negative {
                    self.take()?;
                }
                let first = self.ty()?.0;
                let (trait_path, target) = if self.eat("for")? {
                    (Some(first), self.ty()?.0)
                } else {
                    (None, first)
                };
                where_clause = self.where_clause()?;
                let (items, attrs) = self.item_body(Owner::Impl)?;
                inner = Some(attrs);
                ItemKind::Impl {
                    constant: qualifiers.constant,
                    unsafe_: qualifiers.is_unsafe(),
                    negative,
                    trait_path,
                    target,
                    items,
                }
            }
            "static" | "const" => {
                let keyword = self.take()?;
                let is_static = self.spelling(keyword) == "static";
                let mutable = is_static && self.eat("mut")?;
                name = Some(if !is_static && self.text()? == "_" {
                    self.take()?
                } else {
                    self.identifier()?
                });
                self.expect(":")?;
                let ty = self.ty()?.0;
                let value = if self.eat("=")? {
                    Some(self.expression()?)
                } else {
                    None
                };
                self.expect(";")?;
                self.check_definition(owner, value.is_some())?;
                if is_static {
                    ItemKind::Static {
                        mutable,
                        unsafe_: qualifiers.is_unsafe(),
                        safe: qualifiers.is_safe(),
                        ty,
                        value,
                    }
                } else {
                    ItemKind::Const(ty, value)
                }
            }
            "type" => {
                let keyword = self.take()?;
                name = Some(self.identifier()?);
                generics = self.generic_parameters()?;
                let bounds = if self.eat(":")? {
                    self.bounds()?
                } else {
                    Children::default()
                };
                let where_start = self.scratch.len();
                self.where_predicates()?;
                let ty = if self.eat("=")? {
                    let ty = self.ty()?.0;
                    self.where_predicates()?;
                    Some(ty)
                } else {
                    None
                };
                where_clause = self.list(where_start);
                self.expect(";")?;
                self.check_definition(owner, ty.is_some())?;
                if owner == Owner::External {
                    // rustc parses the whole alias grammar here and rejects
                    // the rest only in an item that configuration keeps.
                    self.check_foreign_type(
                        !bounds.is_empty(),
                        !generics.is_empty(),
                        !where_clause.is_empty(),
                    )?;
                    ItemKind::ForeignType(keyword)
                } else {
                    ItemKind::TypeAlias(bounds, ty)
                }
            }
            "mod" => {
                self.take()?;
                name = Some(self.identifier()?);
                if self.eat(";")? {
                    ItemKind::Module(qualifiers.is_unsafe(), None)
                } else {
                    let entry = self.macro_events.as_ref().map(Vec::len);
                    let (items, attrs) = self.item_body(Owner::Free)?;
                    if let Some(entry) = entry {
                        let exit =
                            self.required_events()?
                                .len()
                                .checked_sub(1)
                                .ok_or(Diagnostic {
                                    offset: start,
                                    message: "missing module exit event",
                                })?;
                        module_event = Some((entry, exit));
                    }
                    inner = Some(attrs);
                    ItemKind::Module(qualifiers.is_unsafe(), Some(items))
                }
            }
            "use" => {
                self.take()?;
                let tree = self.use_tree()?;
                self.expect(";")?;
                ItemKind::Use(tree)
            }
            "macro_rules" if self.next_text()? == "!" => {
                let (macro_name, definition) = self.legacy_macro()?;
                name = Some(macro_name);
                definition
            }
            "macro" => {
                self.take()?;
                name = Some(self.identifier()?);
                self.modern_macro()?
            }
            _ => {
                let path = self.simple_path()?;
                self.expect("!")?;
                let braced = self.text()? == "{";
                let site = MacroSite::Items(match owner {
                    Owner::Free | Owner::Fragment => ItemOwner::Free,
                    Owner::Trait => ItemOwner::Trait,
                    Owner::Impl => ItemOwner::Impl,
                    Owner::External => ItemOwner::External,
                });
                let invocation = self.macro_invocation(path, site)?;
                if !braced {
                    self.expect(";")?;
                }
                ItemKind::MacroInvocation(invocation)
            }
        };

        self.validate_item_owner(owner, &kind, visibility, start)?;
        let modifier = self.item_modifier(&kind, modifier, start)?;
        let definition = matches!(
            kind,
            ItemKind::MacroRules(_) | ItemKind::MacroDeclaration(..)
        );
        let has_local_macros =
            matches!(kind, ItemKind::Function { .. }) && self.macro_definitions != previous_macros;
        let file_module = matches!(kind, ItemKind::Module(_, None));
        let id = ItemId(self.table_index(self.arena.items.records.len())?);
        self.arena.items.records.push(Item {
            name,
            visibility,
            generics,
            where_clause,
            kind,
        });
        let node = self.push(start, Syntax::Item(id, modifier));
        if let Some(entry) = function_entry {
            let event = &mut self.required_events()?[entry];
            debug_assert!(matches!(event, MacroEvent::EnterScope));
            *event = MacroEvent::EnterFunction(node);
        }
        if definition {
            self.macro_definitions += u32::from(self.macro_events.is_some());
            self.macro_event(MacroEvent::Definition(node));
        } else {
            self.macro_event(MacroEvent::Item(node, has_local_macros));
        }
        if let Some((entry, exit)) = module_event {
            let events = self.required_events()?;
            events[entry] = MacroEvent::EnterModule(node);
            events[exit] = MacroEvent::ExitModule(node);
        } else if file_module {
            self.macro_event(MacroEvent::FileModule(node));
        }
        Ok(if let Some(attrs) = inner {
            self.attach(node, attachment, attrs, Some(start))?
        } else {
            node
        })
    }

    /// An `item` fragment is parsed without an owner, as rustc parses one.
    /// The owner it lands in decides which kinds of item it may be, as when
    /// parsing in place. Whether it needs a definition is checked after
    /// configuration, since a disabled item is never validated.
    fn place_fragment_item(&mut self, owner: Owner, node: NodeId) -> Result<()> {
        if owner == Owner::Fragment {
            return Ok(());
        }
        let mut subject = node;
        while let Syntax::Attributed(_, _, inner) = self.arena.node(subject).kind {
            subject = inner;
        }
        let Syntax::Item(id, _) = self.arena.node(subject).kind else {
            return Ok(());
        };
        let item = &mut self.arena.items.records[id.0 as usize];
        if let ItemKind::Function { qualifiers, .. } = &mut item.kind {
            qualifiers.associated = matches!(owner, Owner::Trait | Owner::Impl);
        }
        if !owner_permits(owner, &item.kind) {
            return Err(self.error("item is not permitted in this owner")?);
        }
        Ok(())
    }

    fn validate_item_owner(
        &mut self,
        owner: Owner,
        kind: &ItemKind,
        visibility: Visibility,
        start: Offset,
    ) -> Result<()> {
        if !owner_permits(owner, kind) {
            return Err(self.error("item is not permitted in this owner")?);
        }

        if !matches!(visibility, Visibility::Private)
            && matches!(kind, ItemKind::MacroRules(_) | ItemKind::MacroInvocation(_))
        {
            return Err(Diagnostic {
                offset: start,
                message: "macro items cannot have visibility",
            });
        }

        Ok(())
    }

    fn item_modifier(
        &mut self,
        kind: &ItemKind,
        modifier: Option<Modifier>,
        start: Offset,
    ) -> Result<Option<ModifierId>> {
        let Some(modifier) = modifier else {
            return Ok(None);
        };
        let allowed = match modifier {
            Modifier::Final(_) => matches!(kind, ItemKind::Function { .. }),
            Modifier::ImplRestriction(_) => matches!(kind, ItemKind::Trait { .. }),
            Modifier::Default(_) => matches!(
                kind,
                ItemKind::Function { .. }
                    | ItemKind::Impl { .. }
                    | ItemKind::Const(..)
                    | ItemKind::TypeAlias(..)
            ),
        };
        if !allowed {
            return Err(Diagnostic {
                offset: start,
                message: "modifier is not permitted on this item",
            });
        }
        self.arena.items.modifiers.push(modifier);
        Ok(NonZeroU32::new(self.table_index(self.arena.items.modifiers.len())?).map(ModifierId))
    }

    fn item_qualifiers(&mut self) -> Result<FunctionQualifiers> {
        let mut qualifiers = FunctionQualifiers::default();
        if self.text()? == "const"
            && matches!(
                self.next_text()?,
                "fn" | "unsafe" | "safe" | "async" | "extern" | "trait" | "impl"
            )
        {
            self.take()?;
            qualifiers.constant = true;
        }
        qualifiers.asynchronous = self.eat("async")?;
        if self.eat("unsafe")? {
            qualifiers.safety = Safety::Unsafe;
        } else if self.text()? == "safe" && matches!(self.next_text()?, "fn" | "extern" | "static")
        {
            self.take()?;
            qualifiers.safety = Safety::Safe;
        }
        if self.eat("extern")? {
            qualifiers.foreign = Some(ExternQualifier { abi: self.abi()? });
        }

        let keyword = self.text()?;
        let qualifiers_fit = match keyword {
            "fn" => true,
            "trait" | "impl" if qualifiers.constant => {
                !qualifiers.asynchronous && !qualifiers.external()
            }
            "{" if qualifiers.external() => {
                !qualifiers.constant && !qualifiers.asynchronous && !qualifiers.is_safe()
            }
            "crate" if qualifiers.external() => {
                qualifiers.abi().is_none()
                    && !qualifiers.constant
                    && !qualifiers.asynchronous
                    && !qualifiers.is_unsafe()
                    && !qualifiers.is_safe()
            }
            _ => {
                !qualifiers.constant
                    && !qualifiers.asynchronous
                    && !qualifiers.external()
                    && (!qualifiers.is_unsafe()
                        || matches!(keyword, "mod" | "trait" | "impl" | "static")
                        || keyword == "auto" && self.next_text()? == "trait")
                    && (!qualifiers.is_safe() || keyword == "static")
            }
        };
        if !qualifiers_fit {
            return Err(self.error("unexpected item qualifier")?);
        }
        Ok(qualifiers)
    }

    /// Free and impl items need a definition, and external items cannot have
    /// one. A crate parse defers the error until configuration shows whether
    /// the item is kept; the next node lies inside the item.
    fn check_definition(&mut self, owner: Owner, definition: bool) -> Result<()> {
        let message = match (owner, definition) {
            (Owner::Free | Owner::Impl, false) => ItemError::MissingDefinition,
            (Owner::External, true) => ItemError::ExternalDefinition,
            _ => return Ok(()),
        };
        self.defer_item_error(message)
    }

    /// rustc's checks of an external `type`, after its body: bounds,
    /// generic parameters, then a `where` clause.
    fn check_foreign_type(&mut self, bounds: bool, generics: bool, clause: bool) -> Result<()> {
        let message = if bounds {
            ItemError::ExternalBounds
        } else if generics {
            ItemError::ExternalGenerics
        } else if clause {
            ItemError::ExternalWhere
        } else {
            return Ok(());
        };
        self.defer_item_error(message)
    }

    /// Report `message` at the item about to be pushed, once configuration
    /// keeps it.
    fn defer_item_error(&mut self, message: ItemError) -> Result<()> {
        let diagnostic = self.error(message.text())?;
        let node = NodeId::new(self.arena.len());
        // An attribute can replace the enclosing item, including its
        // children. Its event stream then skips their checks as well.
        if self.procedural_items && self.macro_events.is_some() {
            self.macro_event(MacroEvent::InvalidItem(node, diagnostic.offset, message));
            return Ok(());
        }
        match &mut self.definitions {
            Some(pending) => {
                pending.push((node, diagnostic));
                Ok(())
            }
            None => Err(diagnostic),
        }
    }

    fn modern_macro(&mut self) -> Result<ItemKind> {
        if self.text()? == "{" {
            return Ok(ItemKind::MacroDeclaration(None, self.macro_capture()?));
        }
        if self.text()? != "(" {
            return Err(self.error("expected a macro parameter list")?);
        }
        let matcher = NonZeroU32::new(self.macro_capture()? + 1);
        if self.text()? != "{" {
            return Err(self.error("expected a macro body")?);
        }
        Ok(ItemKind::MacroDeclaration(matcher, self.macro_capture()?))
    }

    fn legacy_macro(&mut self) -> Result<(Span, ItemKind)> {
        self.take()?;
        self.take()?;
        let name = self.identifier()?;
        let braced = self.text()? == "{";
        let capture = self.macro_capture()?;
        if !braced {
            self.expect(";")?;
        }
        Ok((name, ItemKind::MacroRules(capture)))
    }

    pub(super) fn return_type(&mut self) -> Result<Option<NodeId>> {
        if self.eat("->")? {
            Ok(Some(self.ty()?.0))
        } else {
            Ok(None)
        }
    }

    pub(super) fn parameters(
        &mut self,
        mut entry: impl FnMut(&mut Self, bool) -> Result<(NodeId, bool)>,
    ) -> Result<Children> {
        let mark = self.scratch.len();
        while self.text()? != ")" {
            let (parameter, variadic) = entry(self, self.scratch.len() == mark)?;
            self.scratch.push(parameter);
            if !self.eat(",")? || variadic {
                break;
            }
        }
        self.expect(")")?;
        Ok(self.list(mark))
    }

    fn function_parameter(&mut self, first: bool, grammar: Owner) -> Result<(NodeId, bool)> {
        let owner = self.owner_start();
        let attrs = self.attributes(Style::Outer)?;
        let start = self.offset()?;
        let (node, variadic) = if self.eat("...")? {
            (self.push(start, Syntax::Variadic), true)
        } else if grammar == Owner::Trait && self.anonymous_trait_parameter()? {
            let ty = self.ty()?.0;
            let pattern = self
                .arena
                .push(Span { start, end: start }, Syntax::Wildcard);
            (
                self.push(start, Syntax::Parameter(pattern, Some(ty))),
                false,
            )
        } else {
            let (pattern, receiver) = self.parameter_pattern(start)?;
            if receiver != ReceiverKind::None && !first {
                return Err(Diagnostic {
                    offset: start,
                    message: "self receiver must be the first parameter",
                });
            }
            let mut variadic = false;
            let ty = if self.eat(":")? {
                if receiver == ReceiverKind::Reference {
                    return Err(self.error("type is not allowed on a reference receiver")?);
                }
                variadic = receiver == ReceiverKind::None && self.eat("...")?;
                Some(if variadic {
                    self.push(start, Syntax::Variadic)
                } else {
                    self.ty()?.0
                })
            } else if receiver != ReceiverKind::None {
                None
            } else {
                return Err(self.error("function parameter requires a type")?);
            };
            (self.push(start, Syntax::Parameter(pattern, ty)), variadic)
        };
        Ok((self.attach(node, owner, attrs, None)?, variadic))
    }

    fn anonymous_trait_parameter(&mut self) -> Result<bool> {
        let Some(token) = self.peek()? else {
            return Ok(false);
        };
        if self.spelling_view().keyword_edition(token.token.span) != crate::edition::Edition::E2015
        {
            return Ok(false);
        }
        // The 2015 grammar permits a type in place of a pattern and type.
        // Its named parameters use identifiers, wildcards, and simple prefixes.
        let named = match self.text()? {
            "self" => Self::receiver_end(self.next_text()?),
            "mut" | "ref" => true,
            "&" | "&&" => match self.next_text()? {
                "self" => true,
                "mut" => self.third_text()? == "self",
                _ if self.cursor.second.is_some_and(|token| {
                    matches!(token.token.kind, Kind::Lifetime | Kind::RawLifetime)
                }) =>
                {
                    match self.third_text()? {
                        "self" => true,
                        "mut" => self
                            .cursor
                            .peek_fourth()?
                            .is_some_and(|token| self.spelling(token.token.span) == "self"),
                        _ => false,
                    }
                }
                _ => self.third_text()? == ":",
            },
            _ => self.next_text()? == ":",
        };
        Ok(!named)
    }

    fn parameter_pattern(&mut self, start: Offset) -> Result<(NodeId, ReceiverKind)> {
        let spelling = self.text()?;
        let reference = if spelling == "&"
            && let Some(next) = self.cursor.peek_next()?
        {
            let word = self.spelling(next.token.span);
            matches!(next.token.kind, Kind::Lifetime | Kind::RawLifetime)
                || word == "self"
                || (word == "mut" && self.third_text()? == "self")
        } else {
            false
        };
        if reference {
            self.take()?;
        } else if !((spelling == "self" && Self::receiver_end(self.next_text()?))
            || (spelling == "mut" && self.next_text()? == "self"))
        {
            return Ok((self.pattern(false, false)?, ReceiverKind::None));
        }
        let lifetime = if reference {
            self.lifetime(true)?
        } else {
            None
        };
        let binding_start = self.offset()?;
        let mutable = self.eat("mut")?;
        if reference && lifetime.is_none() && !Self::receiver_end(self.next_text()?) {
            // `&mut self::ITEM` shares the receiver prefix. The rest is an
            // ordinary reference pattern and still requires a parameter type.
            let pattern = self.nested(|parser| parser.pattern_atom_inner(false))?;
            let node = self.push(start, Syntax::ReferencePattern(mutable, pattern));
            return Ok((node, ReceiverKind::None));
        }
        let name = self
            .peek()?
            .filter(|token| self.spelling(token.token.span) == "self")
            .ok_or(self.error("expected self")?)?
            .token
            .span;
        self.take()?;
        if let Some(lifetime) = lifetime {
            return Ok((
                self.push(start, Syntax::Receiver(mutable, lifetime)),
                ReceiverKind::Reference,
            ));
        }
        let binding = self.push(
            if reference { name.start } else { binding_start },
            Syntax::Binding {
                mutable: !reference && mutable,
                by_ref: false,
                name,
                subpattern: None,
            },
        );
        Ok(if reference {
            (
                self.push(start, Syntax::ReferencePattern(mutable, binding)),
                ReceiverKind::Reference,
            )
        } else {
            (binding, ReceiverKind::Value)
        })
    }

    fn receiver_end(spelling: &str) -> bool {
        matches!(spelling, ":" | "," | ")")
    }

    pub(super) fn visibility(&mut self, tuple_field: bool) -> Result<Visibility> {
        if CLASSIFIED
            && self.opaque_kind()? == Some(super::FragmentKind::Vis)
            && let Some(opaque) = self.opaque
        {
            let token = self.take_token()?;
            return opaque.visibility(token, &mut self.arena);
        }
        if !self.eat("pub")? {
            return Ok(Visibility::Private);
        }
        if self.text()? != "(" {
            return Ok(Visibility::Public);
        }
        if tuple_field {
            let next = self.next_text()?;
            if next != "in"
                && !(matches!(next, "crate" | "self" | "super") && self.third_text()? == ")")
            {
                return Ok(Visibility::Public);
            }
        }
        self.restriction_path().map(Visibility::Restricted)
    }

    fn restriction_path(&mut self) -> Result<NodeId> {
        self.expect("(")?;
        let with_in = self.eat("in")?;
        if !with_in && !matches!(self.text()?, "crate" | "self" | "super") {
            return Err(self.error("expected visibility restriction")?);
        }
        let path = self.simple_path()?;
        if !with_in && matches!(self.arena.node(path).kind, Syntax::Path(..)) {
            return Err(self.error("nested visibility path requires in")?);
        }
        self.expect(")")?;
        Ok(path)
    }

    fn fields(&mut self) -> Result<(Shape, Children)> {
        if self.eat("{")? {
            Ok((
                Shape::Record,
                self.comma_list("}", None, |parser| parser.field(true))?,
            ))
        } else if self.eat("(")? {
            Ok((
                Shape::Tuple,
                self.comma_list(")", None, |parser| parser.field(false))?,
            ))
        } else {
            Ok((Shape::Unit, Children::default()))
        }
    }

    fn field(&mut self, named: bool) -> Result<NodeId> {
        let owner = self.owner_start();
        let attrs = self.attributes(Style::Outer)?;
        let start = self.offset()?;
        let visibility = self.visibility(!named)?;
        let name = if named {
            let name = self.identifier()?;
            self.expect(":")?;
            Some(name)
        } else {
            None
        };
        let ty = self.ty()?.0;
        let node = self.push(start, Syntax::field_definition(name, visibility, ty));
        self.attach(node, owner, attrs, None)
    }

    fn variant(&mut self) -> Result<NodeId> {
        let owner = self.owner_start();
        let attrs = self.attributes(Style::Outer)?;
        let name = self.identifier()?;
        let (shape, fields) = self.fields()?;
        let discriminant = if self.eat("=")? {
            Some(self.expression()?)
        } else {
            None
        };
        let id = self.table_index(self.arena.items.variants.len())?;
        self.arena.items.variants.push(Variant {
            name,
            shape,
            fields,
            discriminant,
        });
        let node = self.push(name.start, Syntax::Variant(id));
        self.attach(node, owner, attrs, None)
    }

    fn alias(&mut self) -> Result<Option<Span>> {
        if !self.eat("as")? {
            return Ok(None);
        }
        Ok(Some(if self.text()? == "_" {
            self.take()?
        } else {
            self.identifier()?
        }))
    }

    fn use_tree(&mut self) -> Result<NodeId> {
        self.nested(Self::use_tree_inner)
    }

    // Returns the written prefix and whether a path separator ends it.
    fn use_prefix(&mut self, start: Offset) -> Result<(Option<NodeId>, bool)> {
        let absolute = self.eat("::")?;
        let mark = self.scratch.len();
        let mut separator = absolute;
        let mut path_end = self.cursor.end;
        while !matches!(self.text()?, "{" | "*") {
            let segment = self.simple_path_segment().map_err(|mut error| {
                if error.message == "expected path segment" {
                    error.message = "expected use path";
                }
                error
            })?;
            self.scratch.push(segment);
            path_end = self.cursor.end;
            separator = self.eat("::")?;
            if !separator {
                break;
            }
        }
        let prefix = match &self.scratch[mark..] {
            [] if !absolute => None,
            [name] if !absolute => Some(*name),
            _ => {
                let segments = self.arena.list(&self.scratch[mark..]);
                Some(self.arena.push(
                    Span {
                        start,
                        end: path_end,
                    },
                    Syntax::Path(absolute, segments),
                ))
            }
        };
        self.scratch.truncate(mark);
        Ok((prefix, separator))
    }

    fn use_tree_inner(&mut self) -> Result<NodeId> {
        let start = self.offset()?;
        // A path fragment is the whole prefix: only a group or glob can
        // follow its separator.
        let (prefix, separator) =
            if let Some(path) = self.module_path_fragment("expected use path")? {
                let separator = self.eat("::")?;
                if separator && !matches!(self.text()?, "{" | "*") {
                    return Err(self.error("expected use group or glob")?);
                }
                (Some(path), separator)
            } else {
                self.use_prefix(start)?
            };
        let group = self.text()? == "{";
        let glob = self.text()? == "*";
        if (group || glob) && prefix.is_some() && !separator {
            return Err(self.error("use group or glob requires a path separator")?);
        }
        let children = if group {
            self.take()?;
            self.comma_list("}", None, Self::use_tree)?
        } else {
            if glob {
                self.take()?;
            }
            Children::default()
        };
        let alias = if group || glob {
            if self.eat("as")? {
                return Err(self.error("use group or glob cannot be renamed")?);
            }
            None
        } else {
            self.alias()?
                .map(|name| self.arena.push(name, Syntax::Name))
        };
        let id = self.table_index(self.arena.items.use_trees.len())?;
        self.arena.items.use_trees.push(UseTree {
            prefix,
            children,
            glob,
            group,
            alias,
        });
        Ok(self.push(start, Syntax::UseTree(id)))
    }
}
