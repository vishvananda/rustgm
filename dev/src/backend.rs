//! Typed boundary to an optional in-process object backend.
//! Text-only requests never construct or load a backend.
mod assembly;
pub use assembly::{Alternative, Assembly, Group, Operand, Piece, Register};
use std::io;

/// Construct an independent module for one compiler invocation.
pub type Open = fn() -> io::Result<Box<dyn Backend>>;

/// How a native object groups code and data for the linker.
#[derive(Clone, Copy)]
pub enum SectionLayout {
    /// Keep the default layout for standalone course objects.
    Combined,
    /// Allow the linker to discard each unused function or global.
    PerSymbol,
}

/// A single, owned `LowIR` module. The implementation copies borrowed records
/// during each call. Compiled bytes are borrowed from the final module.
pub trait Backend {
    /// Intern a symbol name and return its module-local identifier.
    ///
    /// # Errors
    /// Returns an error if the name is too long or the backend cannot intern it.
    fn symbol(&self, name: &str) -> io::Result<u32>;

    /// Attach a numeric property to a symbol.
    ///
    /// # Errors
    /// Returns an error if the backend rejects the symbol or property.
    fn fact(&self, symbol: u32, key: u32, value: u32) -> io::Result<()>;

    /// Set the symbol name that will appear in the object file.
    ///
    /// # Errors
    /// Returns an error if the name is too long or the backend rejects the mapping.
    fn object_name(&self, symbol: u32, name: &str) -> io::Result<()>;

    /// Register a calling convention and parameter layout.
    ///
    /// # Errors
    /// Returns an error if the parameter count overflows or the signature is rejected.
    fn boundary(
        &self,
        result: u64,
        parameters: &[Parameter],
        boundary: &Boundary,
    ) -> io::Result<u32>;

    /// Declare a function and its linkage.
    ///
    /// # Errors
    /// Returns an error if the backend rejects the declaration.
    fn function(&self, symbol: u32, signature: u32, binding: u32, defined: bool) -> io::Result<()>;

    /// Declare global storage and its initializer.
    ///
    /// # Errors
    /// Returns an error if the initializer is too large or the declaration is rejected.
    fn global(
        &self,
        symbol: u32,
        ty: u64,
        binding: u32,
        storage: u32,
        data: &[Data],
        imported: bool,
    ) -> io::Result<()>;

    /// Install the instructions and local storage for a function.
    ///
    /// # Errors
    /// Returns an error if a table is too large or the backend rejects the body.
    fn body(&self, symbol: u32, body: Body) -> io::Result<()>;

    /// Validate the module and return its object bytes at the requested optimization level.
    ///
    /// # Errors
    /// Returns an error if validation or compilation fails, or the object buffer is invalid.
    fn compile(&mut self, level: u32, layout: SectionLayout) -> io::Result<&[u8]>;

    /// Register an inline assembly template and its operand constraints.
    ///
    /// # Errors
    /// Returns an error if an input is too large or the backend rejects the template.
    fn assembly(&self, assembly: &Assembly<'_>) -> io::Result<u32>;
}
pub const NO_ID: u32 = u32::MAX;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Value {
    pub kind: u8,
    pub float_kind: u8,
    reserved: u16,
    pub index: u32,
}

impl Value {
    #[must_use]
    pub fn new(kind: u8, index: u32) -> Self {
        Self {
            kind,
            index,
            ..Self::default()
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Bits {
    pub low: u64,
    pub high: u64,
}

impl From<[u8; 16]> for Bits {
    fn from(bytes: [u8; 16]) -> Self {
        let [low, high] = bytes.as_chunks::<8>().0 else {
            unreachable!()
        };
        Self {
            low: u64::from_le_bytes(*low),
            high: u64::from_le_bytes(*high),
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Instruction {
    pub op: u8,
    pub sub: u8,
    pub flags: u8,
    pub order: u8,
    pub result: u32,
    next: u32,
    pub location: u32,
    pub ty: u64,
    pub ops: [Value; 3],
    pub extra_first: u32,
    pub extra_count: u32,
    pub immediate: i64,
}

impl Instruction {
    #[must_use]
    pub fn new(op: u8, ty: u64) -> Self {
        Self {
            op,
            ty,
            result: NO_ID,
            next: NO_ID,
            ..Self::default()
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Slot {
    name: u32,
    kind: u8,
    reserved: u8,
    index: u16,
    ty: u64,
}

impl Slot {
    #[must_use]
    pub fn local(ty: u64) -> Self {
        Self {
            ty,
            ..Self::default()
        }
    }
}

#[repr(C)]
#[derive(Default)]
pub struct Parameter {
    pub ty: u64,
    object_bytes: u64,
    pass: u8,
    alias: u8,
    pub classes: u8,
    shape_element: u8,
    shape_count: u16,
    reserved: u16,
}

impl Parameter {
    /// The caller reserves exclusive storage for an indirect Rust result.
    pub(crate) fn indirect_result(&mut self, bytes: u64) {
        self.object_bytes = bytes;
        self.pass = 1; // CPPGM_PASS_INDIRECT_RESULT
        self.alias = 2; // CPPGM_ALIAS_EXCLUSIVE_RESULT
    }

    pub(crate) fn pointer_extent(&mut self, bytes: u64, noalias: bool) {
        self.object_bytes = bytes;
        self.alias = u8::from(noalias); // CPPGM_ALIAS_NOALIAS
    }
}

#[repr(C)]
#[derive(Default)]
pub struct Boundary {
    pub arity: u8,
    effects: u8,
    pub unwind: u8,
    pub returns: u8,
    facts: u8,
    pub result_classes: u8,
    result_shape_element: u8,
    reserved: u8,
    result_shape_count: u16,
    reserved2: u16,
}

#[repr(C)]
#[derive(Default)]
pub struct ArgumentFact {
    pub instruction: u32,
    pub argument: u32,
    pub classes: u8,
    ty: u8,
    shape_element: u8,
    reserved: u8,
    shape_count: u16,
    reserved2: u16,
}

#[repr(C)]
#[derive(Default)]
pub struct Data {
    pub ty: u64,
    pub bits: Bits,
    pub amount: i64,
    pub symbol: u32,
    pub kind: u32,
}
#[derive(Default)]
pub struct Body {
    pub instructions: Vec<Instruction>,
    pub operands: Vec<Value>,
    pub literals: Vec<Bits>,
    pub slots: Vec<Slot>,
    pub layout: Vec<u32>,
    pub facts: Vec<ArgumentFact>,
    pub temps: u32,
}

/// Convert a record count or byte length to the backend's wire width.
///
/// # Errors
/// Returns an error if the length exceeds `u32::MAX`.
pub fn count(len: usize) -> io::Result<u32> {
    u32::try_from(len).map_err(io::Error::other)
}

#[must_use]
pub fn instruction(op: u8, ty: u64) -> Instruction {
    Instruction::new(op, ty)
}
#[must_use]
pub fn local(ty: u64) -> Slot {
    Slot::local(ty)
}
#[must_use]
pub fn literal(bytes: [u8; 16]) -> Bits {
    bytes.into()
}
#[must_use]
pub fn value(kind: u8, index: u32) -> Value {
    Value::new(kind, index)
}
#[must_use]
pub fn empty_value() -> Value {
    Value::default()
}
pub fn set_float_kind(value: &mut Value, kind: u8) {
    value.float_kind = kind;
}
pub fn set_order(inst: &mut Instruction, order: u8) {
    inst.order = order;
}
#[must_use]
pub fn argument_fact(instruction: u32, argument: u32, classes: u8) -> ArgumentFact {
    ArgumentFact {
        instruction,
        argument,
        classes,
        ..ArgumentFact::default()
    }
}
#[must_use]
pub fn register(bank: u8, number: u8, bits: u16, offset: u8) -> Register {
    Register::new(bank, number, bits, offset)
}
#[must_use]
pub fn piece_text(first: u32, end: u32) -> Piece {
    Piece::text(first, end)
}
#[must_use]
pub fn piece_operand(operand: u32, format: u8, bits: u16, offset: u8) -> Piece {
    Piece::operand(operand, format, bits, offset)
}
