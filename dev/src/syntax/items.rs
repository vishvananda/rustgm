use std::num::NonZeroU32;

use super::{Children, NodeId};
use crate::source::{Offset, Span};

#[derive(Clone, Copy, Default)]
pub(crate) enum Visibility {
    #[default]
    Private,
    Public,
    Restricted(NodeId),
}

// Field names always occupy a nonempty source span.
#[derive(Clone, Copy)]
pub(crate) struct FieldName {
    start: Offset,
    end: NonZeroU32,
}

impl FieldName {
    pub(crate) fn new(span: Span) -> Self {
        assert!(span.start < span.end, "empty field name");
        Self {
            start: span.start,
            end: crate::arena_index::slot((span.end - 1) as usize),
        }
    }

    pub(crate) fn span(self) -> Span {
        Span {
            start: self.start,
            end: self.end.get(),
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ItemId(pub(crate) u32);

#[derive(Clone, Copy)]
pub(crate) struct ModifierId(pub(crate) NonZeroU32);

#[derive(Clone, Copy)]
pub(crate) enum Modifier {
    Final(Span),
    Default(Span),
    ImplRestriction(NodeId),
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Shape {
    Unit,
    Tuple,
    Record,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum GenericKind {
    Lifetime,
    Type,
    Const,
}

#[derive(Clone)]
pub(crate) struct Generic {
    pub(crate) kind: GenericKind,
    pub(crate) name: Span,
    pub(crate) ty: Option<NodeId>,
    pub(crate) bounds: Children,
    pub(crate) default: Option<NodeId>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Safety {
    #[default]
    Implicit,
    Safe,
    Unsafe,
}

#[derive(Clone, Copy)]
pub(crate) struct ExternQualifier {
    pub(crate) abi: Option<NodeId>,
}

#[derive(Clone, Default)]
pub(crate) struct FunctionQualifiers {
    pub(crate) associated: bool,
    pub(crate) constant: bool,
    pub(crate) asynchronous: bool,
    pub(crate) safety: Safety,
    pub(crate) foreign: Option<ExternQualifier>,
}

impl FunctionQualifiers {
    pub(crate) fn is_unsafe(&self) -> bool {
        self.safety == Safety::Unsafe
    }
    pub(crate) fn is_safe(&self) -> bool {
        self.safety == Safety::Safe
    }
    pub(crate) fn external(&self) -> bool {
        self.foreign.is_some()
    }
    pub(crate) fn abi(&self) -> Option<NodeId> {
        self.foreign?.abi
    }
}

#[derive(Clone)]
pub(crate) struct FunctionType {
    pub(crate) unsafe_: bool,
    pub(crate) external: bool,
    pub(crate) abi: Option<NodeId>,
    pub(crate) binders: Option<Children>,
    pub(crate) parameters: Children,
    pub(crate) result: Option<NodeId>,
}

#[derive(Clone)]
pub(crate) struct Variant {
    pub(crate) name: Span,
    pub(crate) shape: Shape,
    pub(crate) fields: Children,
    pub(crate) discriminant: Option<NodeId>,
}

#[derive(Clone)]
pub(crate) struct UseTree {
    pub(crate) prefix: Option<NodeId>,
    pub(crate) children: Children,
    pub(crate) glob: bool,
    pub(crate) group: bool,
    pub(crate) alias: Option<NodeId>,
}

#[derive(Clone)]
pub(crate) struct Item {
    pub(crate) name: Option<Span>,
    pub(crate) visibility: Visibility,
    pub(crate) generics: Children,
    pub(crate) where_clause: Children,
    pub(crate) kind: ItemKind,
}

#[derive(Clone)]
pub(crate) enum ItemKind {
    Function {
        qualifiers: FunctionQualifiers,
        parameters: Children,
        result: Option<NodeId>,
        body: Option<NodeId>,
    },
    Struct(Shape, Children),
    Enum(Children),
    Union(Children),
    Trait {
        constant: bool,
        unsafe_: bool,
        auto: bool,
        bounds: Children,
        items: Children,
    },
    TraitAlias(Children),
    Impl {
        constant: bool,
        unsafe_: bool,
        negative: bool,
        trait_path: Option<NodeId>,
        target: NodeId,
        items: Children,
    },
    Const(NodeId, Option<NodeId>),
    Static {
        mutable: bool,
        unsafe_: bool,
        safe: bool,
        ty: NodeId,
        value: Option<NodeId>,
    },
    TypeAlias(Children, Option<NodeId>),
    ForeignType(Span),
    Module(bool, Option<Children>),
    Use(NodeId),
    ExternCrate(Option<Span>),
    ExternBlock(bool, Option<NodeId>, Children),
    MacroRules(u32),
    MacroDeclaration(Option<NonZeroU32>, u32),
    MacroInvocation(NodeId),
}

#[derive(Default)]
pub(crate) struct Items {
    pub(crate) records: Vec<Item>,
    pub(crate) modifiers: Vec<Modifier>,
    pub(crate) generics: Vec<Generic>,
    pub(crate) function_types: Vec<FunctionType>,
    pub(crate) variants: Vec<Variant>,
    pub(crate) use_trees: Vec<UseTree>,
}

pub(super) struct ItemsCheckpoint {
    records: usize,
    modifiers: usize,
    generics: usize,
    function_types: usize,
    variants: usize,
    use_trees: usize,
}

impl Items {
    pub(super) fn checkpoint(&self) -> ItemsCheckpoint {
        ItemsCheckpoint {
            records: self.records.len(),
            modifiers: self.modifiers.len(),
            generics: self.generics.len(),
            function_types: self.function_types.len(),
            variants: self.variants.len(),
            use_trees: self.use_trees.len(),
        }
    }

    pub(super) fn copy_prefix(&self, end: &ItemsCheckpoint) -> Self {
        Self {
            records: self.records[..end.records].to_vec(),
            modifiers: self.modifiers[..end.modifiers].to_vec(),
            generics: self.generics[..end.generics].to_vec(),
            function_types: self.function_types[..end.function_types].to_vec(),
            variants: self.variants[..end.variants].to_vec(),
            use_trees: self.use_trees[..end.use_trees].to_vec(),
        }
    }
}
