//! Compact typed identities and function-owned `LowIR` arenas.
use super::{
    asm::{Assemblies, AssemblyId, Draft},
    vocabulary::{Binary, Convert, Predicate, Type, Unary, Vector},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SymbolId(pub u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SignatureId(pub u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BlockId(pub u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SlotId(pub u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TempId(pub u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ObjectTempId(pub u32);
#[derive(Clone, Copy, Debug)]
pub enum ResultId {
    Scalar(TempId),
    Object(ObjectTempId),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct LiteralId(pub u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SpanId(pub u32);
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MemorySpan {
    pub bytes: u64,
    pub align: u32,
}
#[derive(Clone, Copy, Debug)]
pub enum Storage {
    Scalar(Type),
    Object(SpanId),
}
#[derive(Clone, Copy, Debug)]
pub enum Operand {
    Temporary(TempId),
    ObjectTemporary(ObjectTempId),
    Parameter(u32),
    Slot(SlotId),
    Symbol(SymbolId),
    Global(super::data::GlobalId),
    Literal(LiteralId),
}
#[derive(Clone, Copy, Debug)]
pub struct Value {
    pub ty: Type,
    pub operand: Operand,
}
#[derive(Clone, Copy, Debug)]
pub struct Range {
    pub start: u32,
    pub end: u32,
}
#[derive(Clone, Copy, Debug)]
pub enum CallArguments {
    Scalar(Range),
    Object(Range),
}
#[derive(Clone, Copy, Debug)]
pub enum BoundaryArgument {
    Scalar(Value),
    Object {
        operand: Operand,
        span: SpanId,
        classes: Option<super::boundary::Classes>,
    },
}
#[derive(Default)]
pub struct ObjectFunction {
    pub temporaries: Vec<SpanId>,
    pub arguments: Vec<BoundaryArgument>,
}
#[derive(Clone, Copy, Debug)]
pub enum Literal {
    Integer(u128),
    F32(u32),
    F64(u64),
    Null,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Ordinary,
    Volatile,
}
/// Host unwind regions use CPPGM's typed handler-stack instructions.
#[derive(Clone, Copy, Debug)]
pub enum Exception {
    Try(BlockId),
    Cleanup(BlockId),
    CatchAll,
    End,
    Pointer,
}
#[derive(Clone, Copy, Debug)]
pub enum Operation {
    Exception(Exception),
    VaStart {
        list: Operand,
    },
    VaArg {
        ty: Type,
        list: Operand,
    },
    AtomicLoad {
        ty: Type,
        address: Operand,
        ordering: super::atomic::LoadOrder,
    },
    AtomicStore {
        value: Value,
        address: Operand,
        ordering: super::atomic::StoreOrder,
    },
    AtomicCompareExchange {
        value: Value,
        address: Operand,
        expected: Operand,
        ordering: super::atomic::CompareOrder,
    },
    AtomicExchange {
        value: Value,
        address: Operand,
        ordering: super::atomic::RmwOrder,
    },
    AtomicAddFetch {
        value: Value,
        address: Operand,
        ordering: super::atomic::RmwOrder,
    },
    Copy(Value),
    Address(Operand),
    Index {
        element: Type,
        base: Operand,
        offset: Operand,
    },
    CopyObject {
        span: SpanId,
        source: Operand,
        destination: Operand,
    },
    Load {
        access: Access,
        ty: Type,
        address: Operand,
    },
    Store {
        access: Access,
        value: Value,
        address: Operand,
    },
    Unary {
        op: Unary,
        value: Value,
    },
    Binary {
        op: Binary,
        left: Value,
        right: Operand,
    },
    Compare {
        predicate: Predicate,
        left: Value,
        right: Operand,
    },
    Convert {
        op: Convert,
        value: Value,
    },
    /// One SSE operation; `right` is the second `v128` of a binary shape and
    /// `immediate` the byte of an immediate shape (zero otherwise).
    Vector {
        op: Vector,
        left: Operand,
        right: Option<Operand>,
        immediate: u8,
    },
    Call {
        signature: SignatureId,
        callee: Operand,
        arguments: CallArguments,
    },
    /// An inline assembly invocation: one `ptr` argument per template operand.
    Asm {
        template: AssemblyId,
        arguments: Range,
    },
}
pub struct Instruction {
    pub result: Option<ResultId>,
    pub operation: Operation,
}
#[derive(Clone, Copy, Debug)]
pub enum Terminator {
    Jump(BlockId),
    Branch {
        condition: Operand,
        yes: BlockId,
        no: BlockId,
    },
    Return(Option<Value>),
    ReturnObject {
        operand: Operand,
        span: SpanId,
    },
    Resume,
    Unreachable,
}
pub struct Block {
    pub instructions: Range,
    pub terminator: Terminator,
}
#[derive(Default)]
pub struct Function {
    pub objects: Option<Box<ObjectFunction>>,
    pub slots: Vec<Storage>,
    pub spans: Vec<MemorySpan>,
    pub temporaries: Vec<Type>,
    pub literals: Vec<Literal>,
    pub arguments: Vec<Value>,
    pub instructions: Vec<Instruction>,
    pub blocks: Vec<Block>,
    pub order: Vec<BlockId>,
}
pub enum Signature {
    Scalar(ScalarSignature),
    Object(super::boundary::SignatureIdLocal),
}
pub struct ScalarSignature {
    pub parameters: Range,
    pub result: Type,
    pub noreturn: bool,
    pub variadic: bool,
}
/// Native symbol binding, independent of its canonical source identity.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Binding {
    #[default]
    Strong,
    Weak,
    Internal,
}
impl Binding {
    pub(super) const fn metadata(self) -> Option<&'static str> {
        match self {
            Self::Strong => None,
            Self::Weak => Some("weak"),
            Self::Internal => Some("internal"),
        }
    }
}
pub struct Symbol {
    /// Backend spelling only. Semantic lookup uses `SymbolId` and source definition identities.
    pub name: String,
    pub signature: SignatureId,
    pub entry: bool,
    pub binding: Binding,
    /// The definition executes assembly directly at the ABI entry.
    naked: bool,
    pub body: Option<Function>,
}
impl Symbol {
    #[must_use]
    pub const fn is_naked(&self) -> bool {
        self.naked
    }

    #[must_use]
    pub fn native_binding(&self) -> Binding {
        match (self.entry, self.body.is_some(), self.binding) {
            (false, false, Binding::Weak) => Binding::Weak,
            (false, true, Binding::Internal) => Binding::Internal,
            _ => Binding::Strong,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Name {
    Function(SymbolId),
    Global(super::data::GlobalId),
}
#[derive(Default)]
pub struct Program {
    pub globals: Vec<super::data::Global>,
    pub(super) init_arrays:
        Option<Box<crate::support::hash::HashMap<super::data::GlobalId, Box<str>>>>,
    pub data: Vec<super::data::Item>,
    pub parameters: Vec<Type>,
    pub signatures: Vec<Signature>,
    pub(super) objects: Option<Box<super::boundary::Signatures>>,
    /// Inline assembly templates, allocated only by a program that has one.
    pub(super) assemblies: Option<Box<Assemblies>>,
    pub symbols: Vec<Symbol>,
    pub panic_strategy: crate::support::runtime_checks::PanicStrategy,
    rust_personality: Option<SymbolId>,
    pub(super) names: crate::support::hash::HashMap<String, Name>,
    /// The last installed body's emptied construction vectors, lent to the
    /// next body so functions do not regrow their storage from empty.
    pub(super) spare: Option<Function>,
}
impl Program {
    /// Install the selected Rust runtime's one exact personality symbol.
    ///
    /// # Errors
    /// Rejects an unknown, repeated or incompatible host personality.
    pub fn bind_rust_personality(&mut self, symbol: SymbolId) -> Result<(), &'static str> {
        let function = self
            .symbols
            .get(symbol.0 as usize)
            .ok_or("unknown LowIR Rust unwind personality")?;
        let signature = self.scalar_signature(function.signature)?;
        if self.rust_personality.is_some()
            || function.entry
            || function.name != "rust_eh_personality"
            || self.panic_strategy != crate::support::runtime_checks::PanicStrategy::Unwind
            || signature.noreturn
            || signature.variadic
            || !matches!(signature.result, Type::I32 | Type::U32)
            || self.parameters(function.signature)?
                != [Type::I32, Type::I32, Type::I64, Type::Ptr, Type::Ptr]
        {
            return Err("invalid LowIR Rust unwind personality");
        }
        self.rust_personality = Some(symbol);
        Ok(())
    }

    #[must_use]
    pub const fn rust_personality(&self) -> Option<SymbolId> {
        self.rust_personality
    }
}
/// Move a construction vector's elements into an exact-size vector, leaving
/// the emptied construction capacity behind for reuse.
fn exact<T>(source: &mut Vec<T>) -> Vec<T> {
    let mut result = Vec::with_capacity(source.len());
    result.append(source);
    result
}
impl Function {
    /// An exact-size copy that leaves this function empty for reuse.
    fn take_exact(&mut self) -> Self {
        Self {
            objects: self.objects.take(),
            slots: exact(&mut self.slots),
            spans: exact(&mut self.spans),
            temporaries: exact(&mut self.temporaries),
            literals: exact(&mut self.literals),
            arguments: exact(&mut self.arguments),
            instructions: exact(&mut self.instructions),
            blocks: exact(&mut self.blocks),
            order: exact(&mut self.order),
        }
    }
}
impl Program {
    /// Begin one inline assembly template.
    ///
    /// # Errors
    /// Rejects exhausted identities.
    pub fn assembly(&mut self) -> Result<Draft<'_>, &'static str> {
        Draft::new(self.assemblies.get_or_insert_with(Box::default))
    }
    pub(crate) fn invoke_module_assembly(
        &mut self,
        id: super::asm::AssemblyId,
        arguments: Vec<super::asm::ModuleArgument>,
    ) -> Result<(), &'static str> {
        let assemblies = self
            .assemblies
            .as_deref_mut()
            .ok_or("missing module assembly template")?;
        if assemblies.template(id)?.arguments as usize != arguments.len() {
            return Err("module assembly has the wrong argument count");
        }
        assemblies
            .module_invocations
            .push(super::asm::ModuleInvocation {
                template: id,
                arguments,
            });
        Ok(())
    }
    /// The number of defined templates, or `None` when none was ever begun.
    #[must_use]
    pub fn assembly_templates(&self) -> Option<usize> {
        self.assemblies
            .as_deref()
            .map(|assemblies| assemblies.templates.len())
    }
    /// The inline assembly templates, when the program ever began one.
    #[must_use]
    pub fn assemblies(&self) -> Option<&Assemblies> {
        self.assemblies.as_deref()
    }
    /// A builder for the next body that reuses the emptied storage of the
    /// last installed body.
    pub fn body_builder(&mut self) -> super::builder::Builder {
        super::builder::Builder::reuse(self.spare.take().unwrap_or_default())
    }
    /// Install exactly one function body for a canonical symbol declaration.
    ///
    /// # Errors
    /// Rejects invalid or noncanonical identities and repeated installation.
    pub fn define(&mut self, symbol: SymbolId, body: Function) -> Result<(), &'static str> {
        self.define_body(symbol, body, false)
    }
    pub(crate) fn define_body(
        &mut self,
        symbol: SymbolId,
        mut body: Function,
        naked: bool,
    ) -> Result<(), &'static str> {
        let target = self
            .symbols
            .get(symbol.0 as usize)
            .ok_or("invalid LowIR definition symbol")?;
        if self.names.get(&target.name) != Some(&Name::Function(symbol)) {
            return Err("noncanonical LowIR definition symbol");
        }
        if target.body.is_some() {
            return Err("multiple function definitions for one LowIR symbol");
        }
        let target = &mut self.symbols[symbol.0 as usize];
        if target.binding == Binding::Weak {
            target.binding = Binding::Strong;
        }
        target.naked = naked;
        target.body = Some(body.take_exact());
        self.spare = Some(body);
        Ok(())
    }
    /// # Errors
    /// Rejects invalid or object signature identities.
    pub fn scalar_signature(
        &self,
        signature: SignatureId,
    ) -> Result<&ScalarSignature, &'static str> {
        match self.signatures.get(signature.0 as usize) {
            Some(Signature::Scalar(value)) => Ok(value),
            _ => Err("LowIR signature is not scalar"),
        }
    }
    /// # Errors
    /// Rejects malformed signature parameter ranges and non-scalar signatures.
    pub fn parameters(&self, signature: SignatureId) -> Result<&[Type], &'static str> {
        let list = self.scalar_signature(signature)?.parameters;
        self.parameters
            .get(list.start as usize..list.end as usize)
            .ok_or("invalid LowIR parameter range")
    }
    /// # Errors
    /// Rejects invalid signature identities.
    pub fn noreturn(&self, signature: SignatureId) -> Result<bool, &'static str> {
        match self.signatures.get(signature.0 as usize) {
            Some(Signature::Scalar(value)) => Ok(value.noreturn),
            Some(Signature::Object(_)) => Ok(self.object_boundary(signature)?.noreturn),
            None => Err("invalid LowIR signature"),
        }
    }
    /// # Errors
    /// Rejects invalid signature identities and malformed parameter ranges.
    pub fn compatible(&self, a: SignatureId, b: SignatureId) -> Result<bool, &'static str> {
        match (
            self.signatures.get(a.0 as usize),
            self.signatures.get(b.0 as usize),
        ) {
            (Some(Signature::Scalar(x)), Some(Signature::Scalar(y))) => Ok(x.result == y.result
                && x.noreturn == y.noreturn
                && x.variadic == y.variadic
                && self.parameters(a)? == self.parameters(b)?),
            (Some(Signature::Object(_)), Some(Signature::Object(_))) => {
                Ok(self.object_boundary(a)? == self.object_boundary(b)?)
            }
            (None, _) | (_, None) => Err("invalid LowIR signature comparison"),
            _ => Ok(false),
        }
    }
    /// # Errors
    /// Rejects exhausted compact identities and void parameters.
    pub fn signature(
        &mut self,
        parameters: &[Type],
        result: Type,
        noreturn: bool,
    ) -> Result<SignatureId, &'static str> {
        self.signature_with_arity(parameters, result, noreturn, false)
    }
    /// # Errors
    /// Rejects exhausted compact identities and void parameters.
    pub fn signature_with_arity(
        &mut self,
        parameters: &[Type],
        result: Type,
        noreturn: bool,
        variadic: bool,
    ) -> Result<SignatureId, &'static str> {
        if parameters.contains(&Type::Void) {
            return Err("void LowIR parameter");
        }
        let id = SignatureId(index(self.signatures.len())?);
        let start = index(self.parameters.len())?;
        let end = index(
            self.parameters
                .len()
                .checked_add(parameters.len())
                .ok_or("LowIR parameter space exhausted")?,
        )?;
        self.parameters.extend_from_slice(parameters);
        self.signatures.push(Signature::Scalar(ScalarSignature {
            parameters: Range { start, end },
            result,
            noreturn,
            variadic,
        }));
        Ok(id)
    }
    /// The function symbol declared under the backend spelling `name`.
    #[must_use]
    pub fn function(&self, name: &str) -> Option<SymbolId> {
        match self.names.get(name) {
            Some(&Name::Function(id)) => Some(id),
            _ => None,
        }
    }
    /// # Errors
    /// Rejects invalid signatures, incompatible aliases and exhausted identities.
    pub fn declare(
        &mut self,
        name: String,
        signature: SignatureId,
        entry: bool,
    ) -> Result<SymbolId, &'static str> {
        self.declare_with_binding(name, signature, entry, Binding::Strong)
    }

    /// Reserve a private definition. Its owner retains the returned identity
    /// for recursive calls and must install the body in this unit.
    ///
    /// # Errors
    /// Rejects a reused name, an unknown signature or exhausted identities.
    pub fn internal_function(
        &mut self,
        name: String,
        signature: SignatureId,
    ) -> Result<SymbolId, &'static str> {
        self.declare_with_binding(name, signature, false, Binding::Internal)
    }

    /// Declare a non-entry external function with a weak native reference.
    ///
    /// # Errors
    /// Rejects invalid signatures, incompatible aliases and exhausted identities.
    pub fn declare_weak_function(
        &mut self,
        name: String,
        signature: SignatureId,
    ) -> Result<SymbolId, &'static str> {
        self.declare_with_binding(name, signature, false, Binding::Weak)
    }

    fn declare_with_binding(
        &mut self,
        name: String,
        signature: SignatureId,
        entry: bool,
        binding: Binding,
    ) -> Result<SymbolId, &'static str> {
        if signature.0 as usize >= self.signatures.len() {
            return Err("invalid LowIR signature");
        }
        if let Some(&named) = self.names.get(&name) {
            let Name::Function(id) = named else {
                return Err("LowIR symbol kind conflicts with prior declaration");
            };
            let previous = &self.symbols[id.0 as usize];
            if previous.binding == Binding::Internal || binding == Binding::Internal {
                return Err("LowIR internal function name conflicts with prior symbol");
            }
            if previous.entry != entry || !self.compatible(previous.signature, signature)? {
                return Err("incompatible LowIR symbol declarations");
            }
            if binding == Binding::Strong {
                self.symbols[id.0 as usize].binding = binding;
            }
            return Ok(id);
        }
        let id = SymbolId(index(self.symbols.len())?);
        self.names.insert(name.clone(), Name::Function(id));
        self.symbols.push(Symbol {
            name,
            signature,
            entry,
            binding,
            naked: false,
            body: None,
        });
        Ok(id)
    }
}
pub(super) fn index(value: usize) -> Result<u32, &'static str> {
    u32::try_from(value).map_err(|_| "LowIR identity space exhausted")
}
