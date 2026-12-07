
//! Artifact-local rows contain requests and obligations, never frontend permissions.
//! Artifact-local rows contain requests and obligations, never frontend permissions.
use crate::support::{
use crate::support::{
    crates::{
    crates::{
        CrateIdentity, ExternalDef, Scalar,
        CrateIdentity, ExternalDef, Scalar,
        owner_catalog::{BodyRef, DeclarationRef},
        owner_catalog::{BodyRef, DeclarationRef},
    },
    },
    edition::Edition,
    edition::Edition,
};
};


#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TypeRef(pub u32);
pub struct TypeRef(pub u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BinderRef(pub u32);
pub struct BinderRef(pub u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ApplicationRef(pub u32);
pub struct ApplicationRef(pub u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range {
pub struct Range {
    pub start: u32,
    pub start: u32,
    pub end: u32,
    pub end: u32,
}
}
#[derive(Clone, Debug, PartialEq, Eq)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Declaration {
pub enum Declaration {
    Function {
    Function {
        identity: ExternalDef,
        identity: ExternalDef,
        public: bool,
        public: bool,
    },
    },
    TypeParameter {
    TypeParameter {
        owner: DeclarationRef,
        owner: DeclarationRef,
        ordinal: u32,
        ordinal: u32,
        name: String,
        name: String,
        sized: bool,
        sized: bool,
    },
    },
    /// A real named input binding, distinct from an unnamed incoming value slot.
    /// A real named input binding, distinct from an unnamed incoming value slot.
    ValueParameter {
    ValueParameter {
        body: BodyRef,
        body: BodyRef,
        ordinal: u32,
        ordinal: u32,
        name: String,
        name: String,
    },
    },
    Local {
    Local {
        body: BodyRef,
        body: BodyRef,
        ordinal: u32,
        ordinal: u32,
        name: String,
        name: String,
    },
    },
}
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinderKind {
pub enum BinderKind {
    OriginalFunction,
    OriginalFunction,
    PublicFunction,
    PublicFunction,
    Clause,
    Clause,
}
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Binder {
pub struct Binder {
    pub owner: DeclarationRef,
    pub owner: DeclarationRef,
    pub parent: Option<BinderRef>,
    pub parent: Option<BinderRef>,
    pub kind: BinderKind,
    pub kind: BinderKind,
    pub count: u32,
    pub count: u32,
}
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Convention {
pub enum Convention {
    Rust,
    Rust,
    RustCall,
    RustCall,
    C,
    C,
    Unadjusted,
    Unadjusted,
    CUnwind,
    CUnwind,
}
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Signature {
pub struct Signature {
    pub binder: BinderRef,
    pub binder: BinderRef,
    pub parameters: Range,
    pub parameters: Range,
    pub result: TypeRef,
    pub result: TypeRef,
    pub unsafe_: bool,
    pub unsafe_: bool,
    pub convention: Convention,
    pub convention: Convention,
    pub variadic: bool,
    pub variadic: bool,
}
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type {
pub enum Type {
    Scalar(Scalar),
    Scalar(Scalar),
    Parameter(DeclarationRef),
    Parameter(DeclarationRef),
    Function(Signature),
    Function(Signature),
    FunctionItem(ApplicationRef),
    FunctionItem(ApplicationRef),
    ApplicationSignature(ApplicationRef),
    ApplicationSignature(ApplicationRef),
}
}
/// Complete static applications are data, not selected-call permissions.
/// Complete static applications are data, not selected-call permissions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Application {
pub struct Application {
    pub target: DeclarationRef,
    pub target: DeclarationRef,
    pub arguments: Range,
    pub arguments: Range,
}
}
#[derive(Clone, Debug, PartialEq, Eq)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Calls {
pub struct Calls {
    pub header_types: u32,
    pub header_types: u32,
    pub applications: Vec<Application>,
    pub applications: Vec<Application>,
    pub arguments: Vec<TypeRef>,
    pub arguments: Vec<TypeRef>,
}
}
/// A source-defined Copy contract never becomes a spelling or legacy builtin bit.
/// A source-defined Copy contract never becomes a spelling or legacy builtin bit.
#[derive(Clone, Debug, PartialEq, Eq)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CopyIdentity {
pub enum CopyIdentity {
    LegacyBuiltin,
    LegacyBuiltin,
    Source {
    Source {
        owner: CrateIdentity,
        owner: CrateIdentity,
        declaration: DeclarationRef,
        declaration: DeclarationRef,
    },
    },
}
}
#[derive(Clone, Debug, PartialEq, Eq)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Bound {
pub enum Bound {
    Sized,
    Sized,
    Copy(CopyIdentity),
    Copy(CopyIdentity),
}
}
#[derive(Clone, Debug, PartialEq, Eq)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clause {
pub struct Clause {
    pub owner: DeclarationRef,
    pub owner: DeclarationRef,
    pub site: u32,
    pub site: u32,
    pub subject: TypeRef,
    pub subject: TypeRef,
    pub quantifier: Option<BinderRef>,
    pub quantifier: Option<BinderRef>,
    pub bound: Bound,
    pub bound: Bound,
}
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Function {
pub struct Function {
    pub declaration: DeclarationRef,
    pub declaration: DeclarationRef,
    pub body: BodyRef,
    pub body: BodyRef,
    pub original: TypeRef,
    pub original: TypeRef,
    pub callable: TypeRef,
    pub callable: TypeRef,
    pub original_frame: BinderRef,
    pub original_frame: BinderRef,
    pub callable_frame: BinderRef,
    pub callable_frame: BinderRef,
    /// Complete declared order, including unused slots.
    /// Complete declared order, including unused slots.
    pub parameters: Range,
    pub parameters: Range,
    pub clauses: Range,
    pub clauses: Range,
    pub declared_clauses: u32,
    pub declared_clauses: u32,
    /// Declared const eligibility still requires original and instance checks.
    /// Declared const eligibility still requires original and instance checks.
    pub constant: bool,
    pub constant: bool,
}
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LocalKind {
pub enum LocalKind {
    Parameter(u32),
    Parameter(u32),
    Binding,
    Binding,
    Merge,
    Merge,
    /// Version-thirteen source rows only: a guard's shared binding view,
    /// Version-thirteen source rows only: a guard's shared binding view,
    /// owned by the guard with this ordinal in its original's guard table.
    /// owned by the guard with this ordinal in its original's guard table.
    Guard(u32),
    Guard(u32),
}
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Local {
pub struct Local {
    pub scope: u32,
    pub scope: u32,
    pub storage_parent: Option<u32>,
    pub storage_parent: Option<u32>,
    pub ty: TypeRef,
    pub ty: TypeRef,
    pub kind: LocalKind,
    pub kind: LocalKind,
    pub definition: Option<DeclarationRef>,
    pub definition: Option<DeclarationRef>,
    pub mutable: bool,
    pub mutable: bool,
    pub site: u32,
    pub site: u32,
}
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueKind {
pub enum ValueKind {
    Unit,
    Unit,
    Read(u32),
    Read(u32),
    Constrain(u32),
    Constrain(u32),
    Function(ApplicationRef),
    Function(ApplicationRef),
    Call {
    Call {
        signature: TypeRef,
        signature: TypeRef,
        callee: u32,
        callee: u32,
        arguments: Range,
        arguments: Range,
        site: u32,
        site: u32,
    },
    },
}
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Value {
pub struct Value {
    pub ty: TypeRef,
    pub ty: TypeRef,
    pub kind: ValueKind,
    pub kind: ValueKind,
}
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
pub enum Action {
    StorageLive(u32),
    StorageLive(u32),
    StorageDead(u32),
    StorageDead(u32),
    StorageEnd { first: u32, last: u32 },
    StorageEnd { first: u32, last: u32 },
    Evaluate(u32),
    Evaluate(u32),
    Store { local: u32, value: u32 },
    Store { local: u32, value: u32 },
    CheckInitialized(u32),
    CheckInitialized(u32),
    Mention(u32),
    Mention(u32),
}
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Statement {
pub struct Statement {
    pub site: u32,
    pub site: u32,
    pub action: Action,
    pub action: Action,
}
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Terminator {
pub enum Terminator {
    Return(u32),
    Return(u32),
    Jump(u32),
    Jump(u32),
    Unreachable,
    Unreachable,
    /// Version-twelve source rows only. The condition is a value of this body
    /// Version-twelve source rows only. The condition is a value of this body
    /// whose actual type must be `bool`; both successors are body-local blocks.
    /// whose actual type must be `bool`; both successors are body-local blocks.
    /// It carries no proof that either edge is taken or that the value is ready.
    /// It carries no proof that either edge is taken or that the value is ready.
    Branch {
    Branch {
        condition: u32,
        condition: u32,
        yes: u32,
        yes: u32,
        no: u32,
        no: u32,
    },
    },
    /// Version-twelve source rows only. A checked diverging failure under the
    /// Version-twelve source rows only. A checked diverging failure under the
    /// abort runtime contract: no successor, no unwinding and no cleanup edge.
    /// abort runtime contract: no successor, no unwinding and no cleanup edge.
    Panic,
    Panic,
    /// Version-thirteen source rows only. Execution continues at `real`; the
    /// Version-thirteen source rows only. Execution continues at `real`; the
    /// imaginary successor exists for ownership proof and never executes.
    /// imaginary successor exists for ownership proof and never executes.
    FalseEdge {
    FalseEdge {
        real: u32,
        real: u32,
        imaginary: u32,
        imaginary: u32,
    },
    },
    /// Version-fourteen assembly with an exceptional cleanup edge.
    /// Version-fourteen assembly with an exceptional cleanup edge.
    Unwind {
    Unwind {
        normal: u32,
        normal: u32,
        cleanup: u32,
        cleanup: u32,
    },
    },
    /// A lexical scope exit can itself unwind while destroying owned storage.
    /// A lexical scope exit can itself unwind while destroying owned storage.
    UnwindCleanup {
    UnwindCleanup {
        normal: u32,
        normal: u32,
        cleanup: u32,
        cleanup: u32,
        before: u32,
        before: u32,
    },
    },
    /// Resume the exception after the checked edge's scope exits.
    /// Resume the exception after the checked edge's scope exits.
    Resume,
    Resume,
}
}
impl Terminator {
impl Terminator {
    /// Actual body-local successors in wire order; absent slots are `None`.
    /// Actual body-local successors in wire order; absent slots are `None`.
    #[must_use]
    #[must_use]
    pub const fn successors(self) -> [Option<u32>; 2] {
    pub const fn successors(self) -> [Option<u32>; 2] {
        match self {
        match self {
            Self::Jump(target) => [Some(target), None],
            Self::Jump(target) => [Some(target), None],
            Self::Branch { yes, no, .. } => [Some(yes), Some(no)],
            Self::Branch { yes, no, .. } => [Some(yes), Some(no)],
            Self::FalseEdge { real, imaginary } => [Some(real), Some(imaginary)],
            Self::FalseEdge { real, imaginary } => [Some(real), Some(imaginary)],
            Self::Unwind { normal, cleanup }
            Self::Unwind { normal, cleanup }
            | Self::UnwindCleanup {
            | Self::UnwindCleanup {
                normal, cleanup, ..
                normal, cleanup, ..
            } => [Some(normal), Some(cleanup)],
            } => [Some(normal), Some(cleanup)],
            Self::Return(_) | Self::Unreachable | Self::Panic | Self::Resume => [None, None],
            Self::Return(_) | Self::Unreachable | Self::Panic | Self::Resume => [None, None],
        }
        }
    }
    }
    /// Two-way, imaginary and checked-failure exits require the explicit
    /// Two-way, imaginary and checked-failure exits require the explicit
    /// branch profile; imaginary edges additionally require version thirteen.
    /// branch profile; imaginary edges additionally require version thirteen.
    #[must_use]
    #[must_use]
    pub const fn requires_branch_profile(self) -> bool {
    pub const fn requires_branch_profile(self) -> bool {
        matches!(
        matches!(
            self,
            self,
            Self::Branch { .. } | Self::Panic | Self::FalseEdge { .. }
            Self::Branch { .. } | Self::Panic | Self::FalseEdge { .. }
        )
        )
    }
    }
    #[must_use]
    #[must_use]
    pub const fn exceptional(self) -> bool {
    pub const fn exceptional(self) -> bool {
        matches!(
        matches!(
            self,
            self,
            Self::Unwind { .. } | Self::UnwindCleanup { .. } | Self::Resume
            Self::Unwind { .. } | Self::UnwindCleanup { .. } | Self::Resume
        )
        )
    }
    }
}
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block {
pub struct Block {
    pub statements: Range,
    pub statements: Range,
    pub site: u32,
    pub site: u32,
    pub terminator: Terminator,
    pub terminator: Terminator,
}
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScopeKind {
pub enum ScopeKind {
    Body,
    Body,
    Block,
    Block,
    Statement,
    Statement,
    Tail,
    Tail,
    Condition,
    Condition,
    IfThen,
    IfThen,
    Iteration,
    Iteration,
    Arm,
    Arm,
    Guard,
    Guard,
}
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Scope {
pub struct Scope {
    pub parent: Option<u32>,
    pub parent: Option<u32>,
    pub kind: ScopeKind,
    pub kind: ScopeKind,
    pub site: u32,
    pub site: u32,
}
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Location {
pub enum Location {
    At { block: u32, before: u32 },
    At { block: u32, before: u32 },
    Edge { block: u32, target: u32 },
    Edge { block: u32, target: u32 },
}
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lifetime {
pub enum Lifetime {
    Scope(u32),
    Scope(u32),
    Static,
    Static,
}
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Temporary {
pub struct Temporary {
    pub lifetime: Lifetime,
    pub lifetime: Lifetime,
    pub value: u32,
    pub value: u32,
    pub site: u32,
    pub site: u32,
    pub block: u32,
    pub block: u32,
    pub before: u32,
    pub before: u32,
    pub exits_before: u32,
    pub exits_before: u32,
}
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
pub enum End {
    Scopes { inner: u32, outer: Option<u32> },
    Scopes { inner: u32, outer: Option<u32> },
    Temporaries(Range),
    Temporaries(Range),
    InterruptedLocal(u32),
    InterruptedLocal(u32),
    InterruptedTemporary(u32),
    InterruptedTemporary(u32),
}
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Exit {
pub struct Exit {
    pub location: Location,
    pub location: Location,
    pub end: End,
    pub end: End,
}
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParameterBinding {
pub struct ParameterBinding {
    pub declaration: DeclarationRef,
    pub declaration: DeclarationRef,
    pub input: u32,
    pub input: u32,
    pub local: u32,
    pub local: u32,
}
}
#[derive(Clone, Debug, PartialEq, Eq)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Original {
pub struct Original {
    pub body: BodyRef,
    pub body: BodyRef,
    pub declaration: DeclarationRef,
    pub declaration: DeclarationRef,
    pub result: TypeRef,
    pub result: TypeRef,
    pub sites: u32,
    pub sites: u32,
    pub locals: Vec<Local>,
    pub locals: Vec<Local>,
    pub parameter_bindings: Vec<ParameterBinding>,
    pub parameter_bindings: Vec<ParameterBinding>,
    pub values: Vec<Value>,
    pub values: Vec<Value>,
    pub statements: Vec<Statement>,
    pub statements: Vec<Statement>,
    pub blocks: Vec<Block>,
    pub blocks: Vec<Block>,
    pub scopes: Vec<Scope>,
    pub scopes: Vec<Scope>,
    pub exits: Vec<Exit>,
    pub exits: Vec<Exit>,
    pub temporaries: Vec<Temporary>,
    pub temporaries: Vec<Temporary>,
    pub arguments: Vec<u32>,
    pub arguments: Vec<u32>,
}
}
/// Complete raw input of the first operation family. Unsupported source records
/// Complete raw input of the first operation family. Unsupported source records
/// must reject before construction; no omitted projection/guard/temporary table
/// must reject before construction; no omitted projection/guard/temporary table
/// is inferred to be empty by an exporter.
/// is inferred to be empty by an exporter.
#[derive(Clone, Debug, PartialEq, Eq)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rows {
pub struct Rows {
    pub edition: Edition,
    pub edition: Edition,
    pub declarations: Vec<Declaration>,
    pub declarations: Vec<Declaration>,
    pub declaration_sites: Vec<u32>,
    pub declaration_sites: Vec<u32>,
    pub binders: Vec<Binder>,
    pub binders: Vec<Binder>,
    pub types: Vec<Type>,
    pub types: Vec<Type>,
    pub roots: Vec<TypeRef>,
    pub roots: Vec<TypeRef>,
    pub parameters: Vec<DeclarationRef>,
    pub parameters: Vec<DeclarationRef>,
    pub clauses: Vec<Clause>,
    pub clauses: Vec<Clause>,
    pub functions: Vec<Function>,
    pub functions: Vec<Function>,
    pub originals: Vec<Original>,
    pub originals: Vec<Original>,
    pub calls: Option<Box<Calls>>,
}
}
