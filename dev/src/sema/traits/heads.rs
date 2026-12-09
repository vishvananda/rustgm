//! Shared rigid subject keys for caller assumptions and implementation headers.
pub(in crate::sema) use crate::types::subject_head::Head;
use crate::types::{Primitive, infer::Constructor};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Subject {
    Rigid(Head),
    Integer,
    Float,
}
impl Subject {
    pub fn query(
        store: &crate::types::Store,
        context: &mut crate::types::infer::Context,
        term: crate::types::infer::TermId,
    ) -> Result<Option<Self>, crate::types::infer::Error> {
        let head = context.head(store, term)?;
        Self::classify(context, term, head)
    }
    pub(super) fn candidate(
        store: &crate::types::Store,
        context: &mut crate::types::infer::Context,
        term: crate::types::infer::TermId,
    ) -> Result<Option<Self>, crate::types::infer::Error> {
        let head = context.candidate_head(store, term)?;
        Self::classify(context, term, head)
    }
    fn classify(
        context: &mut crate::types::infer::Context,
        term: crate::types::infer::TermId,
        head: Option<Constructor>,
    ) -> Result<Option<Self>, crate::types::infer::Error> {
        use crate::types::infer::Domain;
        Ok(if let Some(head) = head {
            Some(Self::Rigid(Head::inferred(head)))
        } else {
            match context.unresolved_domain(term)? {
                Some(Domain::Integer) => Some(Self::Integer),
                Some(Domain::Float) => Some(Self::Float),
                Some(Domain::Any) | None => None,
            }
        })
    }
    pub fn heads(self) -> impl Iterator<Item = Head> {
        use Primitive::{
            F16, F32, F64, F128, I8, I16, I32, I64, I128, Isize, U8, U16, U32, U64, U128, Usize,
        };
        const INTEGERS: &[Primitive] = &[
            I8, I16, I32, I64, I128, Isize, U8, U16, U32, U64, U128, Usize,
        ];
        let (head, primitives) = match self {
            Self::Rigid(head) => (Some(head), &[][..]),
            Self::Integer => (None, INTEGERS),
            Self::Float => (None, &[F32, F64, F16, F128][..]),
        };
        head.into_iter()
            .chain(primitives.iter().copied().map(Head::Primitive))
    }
}

impl Head {
    pub const fn inferred(kind: Constructor) -> Self {
        match kind {
            Constructor::Primitive(p) => Self::Primitive(p),
            Constructor::Parameter(id) => Self::Parameter(id),
            Constructor::Closure(id, _) => Self::Closure(id),
            Constructor::Opaque(id, _) => Self::Opaque(id),
            Constructor::Future(id, _) => Self::Future(id),
            Constructor::Dynamic { shape, .. } => Self::Dynamic(shape),
            Constructor::Projection(value) => Self::Projection(value.item()),
            Constructor::Adt(item, _) | Constructor::AdtArgs(item, _) => Self::Nominal(item),
            Constructor::FunctionItem(item, _) | Constructor::FunctionItemArgs(item, _) => {
                Self::FunctionItem(item)
            }
            Constructor::Reference { mutable, .. } => Self::Reference(mutable),
            Constructor::Pointer { mutable } => Self::Pointer(mutable),
            Constructor::Tuple => Self::Tuple,
            Constructor::Array(_) | Constructor::ArrayTerm(_) | Constructor::ArrayInfer(_) => {
                Self::Array
            }
            Constructor::Pattern(constraint) => Self::Pattern(constraint),
            Constructor::Slice => Self::Slice,
            Constructor::Function { .. } => Self::Function,
            Constructor::Never => Self::Never,
            Constructor::Foreign(item) => Self::Foreign(item),
        }
    }
}
