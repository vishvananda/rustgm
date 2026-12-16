use super::{
    BinaryOp, DefId, Graph, Key, Kind, Namespace, NonZeroU32, ROOT, Resolver, ScopeId, Site,
};
use crate::names::source_bindings::Role;
use crate::syntax::UnaryOp;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::names) enum Operator {
    Unary(UnaryOp),
    Binary(BinaryOp),
    Index(bool),
}

macro_rules! operators {
    ($($kind:ident($op:path) => $trait:literal, $method:literal;)*) => {
        impl Operator {
            fn named(name: &str) -> Option<Self> {
                match name {
                    $($trait => Some(Self::$kind($op)),)*
                    "Index" => Some(Self::Index(false)),
                    "IndexMut" => Some(Self::Index(true)),
                    _ => None,
                }
            }

            pub(in crate::names) fn names(self) -> (&'static str, &'static str) {
                match self {
                    $(Self::$kind($op) => ($trait, $method),)*
                    Self::Index(false) => ("Index", "index"),
                    Self::Index(true) => ("IndexMut", "index_mut"),
                    _ => unreachable!(),
                }
            }

            pub(in crate::names) const ALL: &'static [Self] = &[$(Self::$kind($op),)* Self::Index(false), Self::Index(true)];
        }
    };
}

operators! {
    Binary(BinaryOp::Add) => "Add", "add";
    Binary(BinaryOp::Sub) => "Sub", "sub";
    Binary(BinaryOp::Mul) => "Mul", "mul";
    Binary(BinaryOp::Div) => "Div", "div";
    Binary(BinaryOp::Rem) => "Rem", "rem";
    Binary(BinaryOp::BitAnd) => "BitAnd", "bitand";
    Binary(BinaryOp::BitOr) => "BitOr", "bitor";
    Binary(BinaryOp::BitXor) => "BitXor", "bitxor";
    Binary(BinaryOp::Shl) => "Shl", "shl";
    Binary(BinaryOp::Shr) => "Shr", "shr";
    Unary(UnaryOp::Negate) => "Neg", "neg";
    Unary(UnaryOp::Not) => "Not", "not";
    Binary(BinaryOp::AddAssign) => "AddAssign", "add_assign";
    Binary(BinaryOp::SubAssign) => "SubAssign", "sub_assign";
    Binary(BinaryOp::MulAssign) => "MulAssign", "mul_assign";
    Binary(BinaryOp::DivAssign) => "DivAssign", "div_assign";
    Binary(BinaryOp::RemAssign) => "RemAssign", "rem_assign";
    Binary(BinaryOp::AndAssign) => "BitAndAssign", "bitand_assign";
    Binary(BinaryOp::OrAssign) => "BitOrAssign", "bitor_assign";
    Binary(BinaryOp::XorAssign) => "BitXorAssign", "bitxor_assign";
    Binary(BinaryOp::ShlAssign) => "ShlAssign", "shl_assign";
    Binary(BinaryOp::ShrAssign) => "ShrAssign", "shr_assign";
}

impl Operator {
    pub(in crate::names) fn source_value_role(self) -> Option<Role> {
        use BinaryOp::{
            Add, AddAssign, AndAssign, BitAnd, BitOr, BitXor, Div, DivAssign, Mul, MulAssign,
            OrAssign, Rem, RemAssign, Shl, ShlAssign, Shr, ShrAssign, Sub, SubAssign, XorAssign,
        };
        use Operator::{Binary, Unary};
        Some(match self {
            Binary(Add) => Role::Add,
            Binary(Sub) => Role::Sub,
            Binary(Mul) => Role::Mul,
            Binary(Div) => Role::Div,
            Binary(Rem) => Role::Rem,
            Binary(BitAnd) => Role::BitAnd,
            Binary(BitOr) => Role::BitOr,
            Binary(BitXor) => Role::BitXor,
            Binary(Shl) => Role::Shl,
            Binary(Shr) => Role::Shr,
            Binary(AddAssign) => Role::AddAssign,
            Binary(SubAssign) => Role::SubAssign,
            Binary(MulAssign) => Role::MulAssign,
            Binary(DivAssign) => Role::DivAssign,
            Binary(RemAssign) => Role::RemAssign,
            Binary(AndAssign) => Role::BitAndAssign,
            Binary(OrAssign) => Role::BitOrAssign,
            Binary(XorAssign) => Role::BitXorAssign,
            Binary(ShlAssign) => Role::ShlAssign,
            Binary(ShrAssign) => Role::ShrAssign,
            Unary(UnaryOp::Negate) => Role::Neg,
            Unary(UnaryOp::Not) => Role::Not,
            _ => return None,
        })
    }

    pub(in crate::names) fn receiver_borrow(self) -> Option<bool> {
        match self {
            Self::Index(mutable) => Some(mutable),
            op if op.assignment() => Some(true),
            _ => None,
        }
    }

    pub(in crate::names) fn assignment(self) -> bool {
        matches!(self, Self::Binary(op) if op.precedence() == crate::syntax::ASSIGNMENT)
    }
}

#[derive(Clone, Copy)]
pub(in crate::names) struct OperatorHeader {
    pub(in crate::names) operator: Operator,
    pub(in crate::names) definition: DefId,
    pub(in crate::names) subject: DefId,
    pub(in crate::names) rhs: Option<DefId>,
    pub(in crate::names) output: Option<DefId>,
    pub(in crate::names) method: DefId,
    pub(in crate::names) ordinal: usize,
    pub(in crate::names) source: Site,
}

impl Graph {
    pub(in crate::names) fn source_index_trait(&self, mutable: bool) -> Option<DefId> {
        self.role(if mutable { Role::IndexMut } else { Role::Index })
    }

    pub(in crate::names) fn has_index_trait(&self) -> bool {
        self.source_index_trait(false).is_some() || self.index_operator(false).is_some()
    }

    pub(in crate::names) fn index_operator(&self, mutable: bool) -> Option<&OperatorHeader> {
        self.index_operators[usize::from(mutable)]
            .map(|index| &self.operators[index.get() as usize - 1])
    }

    pub(in crate::names) fn operator_trait(&self, definition: DefId) -> Option<&OperatorHeader> {
        let index = self
            .operators
            .binary_search_by_key(&definition, |header| header.definition)
            .ok()?;
        Some(&self.operators[index])
    }

    pub(in crate::names) fn operator_method(&self, method: DefId) -> Option<&OperatorHeader> {
        let index = self
            .operators
            .binary_search_by_key(&method, |header| header.method)
            .ok()?;
        Some(&self.operators[index])
    }
}

impl Resolver {
    pub(super) fn operator_member(&mut self, key: Key) {
        if Some(key.scope) == self.external.ops
            && self.graph.expansion.is_some()
            && let Some(operator) = Operator::named(self.graph.names.get(key.name))
        {
            self.operator_header(operator);
        }
    }

    pub(super) fn operator_glob(&mut self, scope: ScopeId) {
        if Some(scope) == self.external.ops && self.graph.expansion.is_some() {
            for &operator in Operator::ALL {
                let (name, method) = operator.names();
                if self.graph.names.find(name).is_some() || self.graph.names.find(method).is_some()
                {
                    self.operator_header(operator);
                }
            }
        }
    }

    fn operator_header(&mut self, operator: Operator) {
        let (name, method) = operator.names();
        let ops = self.external.ops.unwrap();
        if self.graph.names.find(name).is_some_and(|name| {
            self.graph
                .binding(Key {
                    context: 0,
                    scope: ops,
                    namespace: Namespace::Type,
                    name,
                })
                .is_some()
        }) {
            return;
        }
        if operator == Operator::Index(true) {
            self.operator_header(Operator::Index(false));
        }
        let binary = !matches!(operator, Operator::Unary(_));
        let has_output = !operator.assignment() && operator != Operator::Index(true);
        let (definition, parameters) = self.trait_header(
            ops,
            name,
            if binary { &["Self", "Rhs"] } else { &["Self"] },
            &[],
        );
        let members = self.graph.def(definition).members.unwrap();
        let output = has_output
            .then(|| self.synthetic(members, Namespace::Type, Kind::Alias, "Output", None));
        let method = self.synthetic(members, Namespace::Value, Kind::Function, method, None);
        let parameter = |word| {
            let name = self.graph.names.find(word).unwrap();
            self.graph
                .binding(Key {
                    context: 0,
                    scope: parameters,
                    namespace: Namespace::Type,
                    name,
                })
                .unwrap()
                .def
        };
        let root = self.graph.modules.get(ROOT);
        let source = Site {
            file: root.file,
            node: self
                .graph
                .modules
                .file(root.file)
                .arena
                .child_at(root.items, 0)
                .unwrap(),
        };
        let header = OperatorHeader {
            operator,
            definition,
            subject: parameter("Self"),
            rhs: binary.then(|| parameter("Rhs")),
            output,
            method,
            ordinal: self.prelude_declaration_number(method),
            source,
        };
        if let Operator::Index(mutable) = operator {
            self.graph.index_operators[usize::from(mutable)] =
                NonZeroU32::new(self.graph.operators.len() as u32 + 1);
        }
        self.graph.operators.push(header);
    }
}
