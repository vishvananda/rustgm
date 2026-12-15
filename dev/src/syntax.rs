#[path = "syntax/assembly.rs"]
pub(crate) mod assembly;
#[path = "syntax/configuration.rs"]
pub(crate) mod configuration;
#[path = "syntax/items.rs"]
pub(crate) mod items;
#[path = "syntax/relocate.rs"]
mod relocate;
pub(crate) use relocate::{Installed, Relocation};

use std::fmt;
use std::num::NonZeroU32;
use std::ops::Range;

use crate::lexer::Kind;
use crate::literal::{Store, StoreCheckpoint};
use crate::source::{Offset, Span};
use crate::token_tree::{Forest, Style, TreeId};
use items::{FieldName, ItemId, Items, ModifierId, Visibility};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) struct NodeId(NonZeroU32);

impl NodeId {
    pub(crate) fn new(index: usize) -> Self {
        Self(
            (u32::try_from(index).expect("syntax index") + 1)
                .try_into()
                .unwrap(),
        )
    }

    pub(crate) fn index(self) -> usize {
        (self.0.get() - 1) as usize
    }
}

impl fmt::Display for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.index().fmt(f)
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Children(Option<NonZeroU32>);

impl Children {
    pub(crate) fn is_empty(self) -> bool {
        self.0.is_none()
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum BlockFlavor {
    Plain,
    Unsafe,
    AssemblyLabel,
    AssemblyUnreachable,
    Const,
    Async,
    AsyncMove,
    Gen,
    GenMove,
}

impl BlockFlavor {
    pub(crate) fn is_resumable(self) -> bool {
        matches!(
            self,
            Self::Async | Self::AsyncMove | Self::Gen | Self::GenMove
        )
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum PatternFlavor {
    Tuple,
    Slice,
    Variant,
    Or,
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum TypeFlavor {
    Tuple,
    Slice,
    Array,
    Ref,
    RefMut,
    PointerConst,
    PointerMut,
    Pattern,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnaryOp {
    Negate,
    Not,
    Deref,
    Borrow,
    BorrowMut,
    RawConst,
    RawMut,
    Try,
    Await,
}

impl UnaryOp {
    pub(crate) fn spelling(self) -> &'static str {
        match self {
            Self::Negate => "negate",
            Self::Not => "not",
            Self::Deref => "deref",
            Self::Borrow => "borrow",
            Self::BorrowMut => "borrow-mut",
            Self::RawConst => "raw-const",
            Self::RawMut => "raw-mut",
            Self::Try => "try",
            Self::Await => "await",
        }
    }
}

pub(crate) const ASSIGNMENT: u8 = 1;
pub(crate) const RANGE: u8 = 2;
pub(crate) const LOGICAL_OR: u8 = 3;
pub(crate) const LOGICAL_AND: u8 = 4;
pub(crate) const COMPARISON: u8 = 5;
pub(crate) const CAST: u8 = 12;

#[derive(Clone, Copy)]
pub(crate) struct BinaryOperator {
    pub(crate) kind: BinaryOp,
    pub(crate) start: Offset,
}

impl BinaryOperator {
    pub(crate) fn span(self) -> Span {
        Span {
            start: self.start,
            end: self.start + self.kind.spelling().len() as Offset,
        }
    }
}

macro_rules! binary_operators {
    ($($precedence:expr => {$($operator:ident $spelling:literal),+}),+ $(,)?) => {
        #[derive(Clone, Copy, PartialEq, Eq)]
        pub(crate) enum BinaryOp { $($($operator),+),+ }

        impl BinaryOp {
            pub(crate) fn parse(spelling: &str) -> Option<Self> {
                match spelling {
                    $($($spelling => Some(Self::$operator),)+)+
                    _ => None,
                }
            }

            pub(crate) fn spelling(self) -> &'static str {
                match self { $($ (Self::$operator => $spelling,)+)+ }
            }

            pub(crate) fn precedence(self) -> u8 {
                match self { $($(Self::$operator)|+ => $precedence,)+ }
            }
        }
    };
}

binary_operators! {
    ASSIGNMENT => { Assign "=", AddAssign "+=", SubAssign "-=", MulAssign "*=",
                    DivAssign "/=", RemAssign "%=", AndAssign "&=", OrAssign "|=",
                    XorAssign "^=", ShlAssign "<<=", ShrAssign ">>=" },
    LOGICAL_OR => { Or "||" },
    LOGICAL_AND => { And "&&" },
    COMPARISON => { Eq "==", Ne "!=", Lt "<", Le "<=", Gt ">", Ge ">=" },
    6 => { BitOr "|" },
    7 => { BitXor "^" },
    8 => { BitAnd "&" },
    9 => { Shl "<<", Shr ">>" },
    10 => { Add "+", Sub "-" },
    11 => { Mul "*", Div "/", Rem "%" },
}

impl BinaryOp {
    pub(crate) fn compound_operator(self) -> Self {
        use BinaryOp::*;
        match self {
            AddAssign => Add,
            SubAssign => Sub,
            MulAssign => Mul,
            DivAssign => Div,
            RemAssign => Rem,
            AndAssign => BitAnd,
            OrAssign => BitOr,
            XorAssign => BitXor,
            ShlAssign => Shl,
            ShrAssign => Shr,
            _ => unreachable!(),
        }
    }
}

#[derive(Clone)]
pub(crate) struct Node {
    pub(crate) span: Span,
    pub(crate) kind: Syntax,
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(crate) enum BoundConst {
    None,
    Conditional,
    Always,
}

#[derive(Clone, Copy)]
pub(crate) enum Syntax {
    Literal(u32),
    Name,
    CrateRoot,
    MethodName(Span),
    Path(bool, Children),
    Group(NodeId),
    Tuple(Children),
    Array(Children),
    Repeat(NodeId, NodeId),
    Unary(UnaryOp, NodeId),
    Binary(BinaryOperator, NodeId, NodeId),
    Range(bool, Option<NodeId>, Option<NodeId>),
    Cast(NodeId, NodeId),
    Call(NodeId, Children),
    MethodCall(NodeId, Span, Children),
    Index(NodeId, NodeId),
    Field(NodeId, Span),
    Struct(NodeId, Children, Option<NodeId>),
    FieldInit(Span, NodeId),
    Block(BlockFlavor, Children, Option<NodeId>),
    TryBlock(NodeId),
    EmptyStatement,
    Statement(NodeId, bool),
    Let {
        super_let: bool,
        pattern: NodeId,
        ty: Option<NodeId>,
        value: Option<NodeId>,
        otherwise: Option<NodeId>,
    },
    LetCondition(NodeId, NodeId),
    If(NodeId, NodeId, Option<NodeId>),
    Loop(NodeId),
    While(NodeId, NodeId),
    For(NodeId, NodeId, NodeId),
    Label(Span, NodeId),
    Return(Option<NodeId>),
    Yield(Option<NodeId>),
    Break(Option<Span>, Option<NodeId>),
    Continue(Option<Span>),
    Match(NodeId, Children),
    Arm(NodeId, Option<NodeId>, NodeId),
    Closure {
        moving: bool,
        asynchronous: bool,
        static_: bool,
        parameters: Children,
        result: Option<NodeId>,
        body: NodeId,
    },
    ConstClosure(NodeId),
    Parameter(NodeId, Option<NodeId>),
    Macro(NodeId, u32),
    Expansion(Children, Option<NodeId>),
    AssemblyArguments(Children, Children, u16, assembly::template::ClobberAbis),
    AssemblyValueOperand(NodeId, Span, assembly::template::OperandClass),
    AssemblyOperand(
        Option<NodeId>,
        Option<NodeId>,
        Span,
        assembly::AssemblyRegister,
        bool,
    ),
    AssemblyAssignment(NodeId, NodeId),
    AssemblyOutputs(NodeId, Children),
    InlineAssembly(u32, Children),
    AssemblyWord(u8, bool),
    AssemblyRegisterValue(u8),
    AssemblyPointer(u8),
    NakedAssembly(u32, Children),
    GlobalAssembly(u32, Children),
    MemoryAssembly(assembly::MemoryAssembly, Children, u16),
    CpuId([NodeId; 2], bool),
    DivideWide([NodeId; 3], u8),
    FloatAssembly(assembly::FloatAssembly, [Option<NodeId>; 3], u8),
    MaskedAssembly(assembly::MaskedMove, [Option<NodeId>; 3], u8),
    StreamingStore(assembly::StreamingMove, [NodeId; 2], bool),
    StreamingLoad(assembly::StreamingMove, NodeId),
    ScalarAssembly(assembly::ScalarAssembly, [Option<NodeId>; 2], bool),
    LayoutOffset(NodeId, NodeId),
    FieldRepresentation(NodeId, NodeId),
    Binding {
        mutable: bool,
        by_ref: bool,
        name: Span,
        subpattern: Option<NodeId>,
    },
    Wildcard,
    RestPattern,
    InferType,
    NeverType,
    Pattern(PatternFlavor, Option<NodeId>, Children),
    ReferencePattern(bool, NodeId),
    Type(TypeFlavor, Children),
    Crate(Children),
    Item(ItemId, Option<ModifierId>),
    Attributed(u32, u32, NodeId),
    DeferredLiteral(Kind, Offset),
    Applied(NodeId, Children, Option<NodeId>, bool), // Parenthesized arguments.
    Qualified(NodeId, Option<NodeId>, NodeId),
    Constraint(NodeId, Option<NodeId>, Children),
    Bound(bool, Option<Children>, NodeId, BoundConst),
    Generic(u32),
    Where(Option<Children>, NodeId, Children),
    FunctionType(u32),
    TraitType(bool, Children),
    PreciseCapture(Children),
    FieldDefinition(Option<FieldName>, bool, NodeId),
    RestrictedFieldDefinition(Option<FieldName>, NodeId, NodeId),
    Variant(u32),
    UseTree(u32),
    StructPattern(NodeId, Children, bool),
    PatternField(Span, NodeId),
    PatternRange(Option<NodeId>, Option<NodeId>, RangeEnd),
    Receiver(bool, Span),
    GenericMethodCall(NodeId, NodeId, Children),
    Variadic,
}

#[derive(Clone, Copy)]
pub(crate) enum RangeEnd {
    Exclusive,
    Inclusive,
    Ellipsis(Offset),
}

impl RangeEnd {
    pub(crate) fn inclusive(self) -> bool {
        !matches!(self, Self::Exclusive)
    }
}

impl Syntax {
    pub(crate) fn field_definition(name: Option<Span>, visibility: Visibility, ty: NodeId) -> Self {
        let name = name.map(FieldName::new);
        match visibility {
            Visibility::Private => Self::FieldDefinition(name, false, ty),
            Visibility::Public => Self::FieldDefinition(name, true, ty),
            Visibility::Restricted(path) => Self::RestrictedFieldDefinition(name, path, ty),
        }
    }

    pub(crate) fn field(self) -> Option<(Option<Span>, Visibility, NodeId)> {
        let (name, visibility, ty) = match self {
            Self::FieldDefinition(name, false, ty) => (name, Visibility::Private, ty),
            Self::FieldDefinition(name, true, ty) => (name, Visibility::Public, ty),
            Self::RestrictedFieldDefinition(name, path, ty) => {
                (name, Visibility::Restricted(path), ty)
            }
            _ => return None,
        };
        Some((name.map(FieldName::span), visibility, ty))
    }
}

#[derive(Clone)]
pub(crate) struct AttributeCapture {
    pub(crate) span: Span,
    pub(crate) style: Style,
    pub(crate) bracket: Option<TreeId>,
}

// An attributed production constructs a contiguous subtree in postorder.
// The configuration pass can skip by ranges without scanning ordinary nodes.
pub(crate) struct Attachment {
    pub(crate) owner: NodeId,
    pub(crate) first_node: NodeId,
    pub(crate) first_attachment: u32,
    pub(crate) deferred_end: u32,
}

#[derive(Default)]
pub(crate) struct Arena {
    nodes: Vec<Node>,
    // A nonempty list is prefixed by its length. The node holds only its
    // position in this arena, and empty lists need no storage.
    children: Vec<NonZeroU32>,
    pub(crate) literals: Store,
    pub(crate) captures: Vec<Range<TreeId>>,
    pub(crate) forest: Forest,
    pub(crate) items: Items,
    pub(crate) attributes: Vec<AttributeCapture>,
    pub(crate) at_bindings: Option<Vec<NodeId>>,
    pub(crate) has_super_let: bool,
}

pub(crate) struct ArenaCheckpoint {
    pub(crate) nodes: usize,
    children: usize,
    literals: StoreCheckpoint,
    captures: usize,
    trees: usize,
    items: items::ItemsCheckpoint,
    attributes: usize,
}

impl Arena {
    pub(crate) fn checkpoint(&self) -> ArenaCheckpoint {
        debug_assert!(self.at_bindings.is_none());
        ArenaCheckpoint {
            nodes: self.nodes.len(),
            children: self.children.len(),
            literals: self.literals.checkpoint(),
            captures: self.captures.len(),
            trees: self.forest.nodes.len(),
            items: self.items.checkpoint(),
            attributes: self.attributes.len(),
        }
    }

    pub(crate) fn copy_prefix(&self, end: &ArenaCheckpoint) -> Self {
        Self {
            nodes: self.nodes[..end.nodes].to_vec(),
            children: self.children[..end.children].to_vec(),
            literals: self.literals.copy_prefix(&end.literals),
            captures: self.captures[..end.captures].to_vec(),
            forest: Forest {
                nodes: self.forest.nodes[..end.trees].to_vec(),
            },
            items: self.items.copy_prefix(&end.items),
            attributes: self.attributes[..end.attributes].to_vec(),
            at_bindings: None,
            has_super_let: self.has_super_let,
        }
    }

    pub(crate) fn path_mark(&self) -> (usize, usize) {
        (self.nodes.len(), self.children.len())
    }

    pub(crate) fn release_path(&mut self, (nodes, children): (usize, usize)) {
        self.nodes.truncate(nodes);
        self.children.truncate(children);
    }

    pub(crate) fn len(&self) -> usize {
        self.nodes.len()
    }

    pub(crate) fn materialize_literal(&mut self, id: NodeId, literal: u32) {
        self.nodes[id.index()].kind = Syntax::Literal(literal);
    }

    pub(crate) fn replace_call_arguments(&mut self, id: NodeId, callee: NodeId, args: &[NodeId]) {
        let arguments = self.list(args);
        self.nodes[id.index()].kind = Syntax::Call(callee, arguments);
    }

    pub(crate) fn push(&mut self, span: Span, kind: Syntax) -> NodeId {
        let id = NodeId::new(self.nodes.len());
        self.nodes.push(Node { span, kind });
        id
    }

    pub(crate) fn set_end(&mut self, id: NodeId, end: Offset) {
        self.nodes[id.index()].span.end = end;
    }

    pub(crate) fn list(&mut self, children: &[NodeId]) -> Children {
        let len = u32::try_from(children.len()).expect("child count");
        let Some(len) = NonZeroU32::new(len) else {
            return Children(None);
        };
        let index = u32::try_from(self.children.len() + 1).expect("child list index");
        self.children.reserve(1 + children.len());
        self.children.push(len);
        self.children.extend(children.iter().map(|child| child.0));
        Children(NonZeroU32::new(index))
    }

    pub(crate) fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id.index()]
    }

    pub(crate) fn set_kind(&mut self, id: NodeId, kind: Syntax) {
        self.nodes[id.index()].kind = kind;
    }

    pub(crate) fn set_start(&mut self, id: NodeId, start: Offset) {
        self.nodes[id.index()].span.start = start;
    }

    pub(crate) fn trim_owned_children(&mut self, list: Children, len: usize) -> Children {
        let Some(count) = NonZeroU32::new(len as u32) else {
            return Children::default();
        };
        let start = list.0.unwrap().get() as usize - 1;
        debug_assert!(count <= self.children[start]);
        self.children[start] = count;
        list
    }

    pub(crate) fn replace(&mut self, target: NodeId, replacement: NodeId) {
        self.nodes[target.index()] = self.node(replacement).clone();
    }

    pub(crate) fn restore_invocation(
        &mut self,
        node: NodeId,
        span: Span,
        path: NodeId,
        capture: u32,
    ) {
        self.nodes[node.index()] = Node {
            span,
            kind: Syntax::Macro(path, capture),
        };
    }

    pub(crate) fn nodes(&self) -> impl DoubleEndedIterator<Item = (NodeId, &Node)> {
        self.nodes
            .iter()
            .enumerate()
            .map(|(i, node)| (NodeId::new(i), node))
    }

    pub(crate) fn children(
        &self,
        list: Children,
    ) -> impl ExactSizeIterator<Item = NodeId> + DoubleEndedIterator + '_ {
        self.child_words(list).iter().copied().map(NodeId)
    }

    pub(crate) fn child_at(&self, list: Children, index: usize) -> Option<NodeId> {
        self.child_words(list).get(index).copied().map(NodeId)
    }

    fn child_words(&self, list: Children) -> &[NonZeroU32] {
        match list.0 {
            Some(index) => {
                let entries = &self.children[(index.get() - 1) as usize..];
                &entries[1..=entries[0].get() as usize]
            }
            None => &[],
        }
    }
}
