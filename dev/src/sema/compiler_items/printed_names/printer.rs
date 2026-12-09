//! rustc's type name printer for the types it spells: primitives, `str`,
//! `!`, tuples, arrays, slices, references, raw pointers, function pointers,
//! and the nominal, function item, constructor and closure types whose
//! declaration paths `paths` spells. A reference's lifetime is left out
//! unless a function pointer binds it, which prints `'_`; a lifetime
//! argument of a path is erased to `'_`.
use crate::{
    resolve::expansion::Report,
    sema::model::Declarations,
    types::{
        Kind, ListId, Primitive, RegionId, TypeId,
        arguments::{Argument, ConstId, ConstKind},
        callable::{Abi, Convention},
        parameters::ParameterId,
    },
};
use std::fmt::Write as _;

/// A name longer than this is refused instead of being printed further.
const LIMIT: usize = 1 << 16;

/// What a declaration's parameter stands for while one of its templates is
/// printed: an argument of the closed instance, or text already printed.
#[derive(Clone)]
pub(super) enum Binding {
    Argument(Argument),
    Text(Box<str>),
}

pub(super) struct Printer<'a> {
    pub(super) facts: &'a Declarations,
    pub(super) report: &'a Report,
    pub(super) text: String,
    /// The parameters of the templates being printed and what they stand for.
    pub(super) bindings: Vec<(ParameterId, Binding)>,
    /// Function pointer binders open around the type being printed.
    binders: u16,
    /// Declaration paths open around the one being printed.
    pub(super) depth: u16,
}
impl<'a> Printer<'a> {
    pub(super) fn name(
        facts: &'a Declarations,
        report: &'a Report,
        ty: TypeId,
    ) -> Result<String, &'static str> {
        let mut printer = Self {
            facts,
            report,
            text: String::new(),
            bindings: Vec::new(),
            binders: 0,
            depth: 0,
        };
        printer.ty(ty)?;
        Ok(printer.text)
    }
    pub(super) fn push(&mut self, text: &str) -> Result<(), &'static str> {
        if self.text.len().saturating_add(text.len()) > LIMIT {
            return Err("type name exceeds its size budget");
        }
        self.text.push_str(text);
        Ok(())
    }
    fn number(&mut self, value: impl std::fmt::Display) -> Result<(), &'static str> {
        if self.text.len() >= LIMIT {
            return Err("type name exceeds its size budget");
        }
        write!(self.text, "{value}").map_err(|_| "type name formatting failed")
    }
    /// The text `print` appends, removed from the name being printed.
    pub(super) fn rendered(
        &mut self,
        print: impl FnOnce(&mut Self) -> Result<(), &'static str>,
    ) -> Result<String, &'static str> {
        let start = self.text.len();
        let printed = print(self);
        let text = self.text.split_off(start);
        printed.map(|()| text)
    }
    /// Print with `bindings` in place of the current ones, which return after.
    pub(super) fn with_bindings(
        &mut self,
        bindings: Vec<(ParameterId, Binding)>,
        print: impl FnOnce(&mut Self) -> Result<(), &'static str>,
    ) -> Result<(), &'static str> {
        let outer = std::mem::replace(&mut self.bindings, bindings);
        let printed = print(self);
        self.bindings = outer;
        printed
    }
    pub(super) fn ty(&mut self, ty: TypeId) -> Result<(), &'static str> {
        let kind = self
            .facts
            .types
            .kind(ty)
            .ok_or("type name has an invalid type")?;
        match kind {
            Kind::Never => self.push("!"),
            Kind::Primitive(primitive) => self.push(primitive.name()),
            Kind::Adt(item, arguments) => self.nominal(item, arguments),
            Kind::Foreign(item) => self.path(crate::resolve::model::DefId(item.0), None),
            Kind::FunctionItem {
                item, arguments, ..
            } => self.function_item(item, arguments),
            Kind::Closure {
                identity,
                arguments,
                ..
            } => self.closure(identity, arguments),
            Kind::Tuple(elements) => {
                let facts = self.facts;
                let elements = facts
                    .types
                    .list(elements)
                    .ok_or("type name has an invalid type list")?;
                self.push("(")?;
                self.separated(elements.iter().map(|&element| Argument::Type(element)))?;
                if elements.len() == 1 {
                    self.push(",")?;
                }
                self.push(")")
            }
            Kind::Array { element, length } => {
                self.push("[")?;
                self.ty(element)?;
                self.push("; ")?;
                self.number(length)?;
                self.push("]")
            }
            Kind::ArrayTerm { element, length } => {
                self.push("[")?;
                self.ty(element)?;
                self.push("; ")?;
                self.constant(length)?;
                self.push("]")
            }
            Kind::Slice(element) => {
                self.push("[")?;
                self.ty(element)?;
                self.push("]")
            }
            Kind::Reference {
                mutable,
                region,
                referent,
            } => {
                self.push("&")?;
                if self.late(region) {
                    self.push("'_ ")?;
                }
                if mutable {
                    self.push("mut ")?;
                }
                self.ty(referent)
            }
            Kind::Pointer { mutable, pointee } => {
                self.push(if mutable { "*mut " } else { "*const " })?;
                self.ty(pointee)
            }
            Kind::Function {
                parameters,
                result,
                unsafe_,
                convention,
                ..
            } => self.pointer(parameters, result, unsafe_, convention),
            Kind::Parameter(parameter) => self.parameter(parameter),
            Kind::Projection(_) => Err("type name requires a closed normalized type"),
            Kind::Dynamic { .. } => Err("type name of a trait object is not implemented"),
            Kind::Opaque(..) | Kind::Future { .. } => {
                Err("type name of an opaque or future type is not implemented")
            }
            Kind::Pattern { .. } => Err("type name of a pattern type is not implemented"),
        }
    }
    /// A lifetime that one of the open function pointers binds.
    fn late(&self, region: RegionId) -> bool {
        region
            .bound_parts()
            .is_some_and(|(depth, _)| depth < self.binders)
    }
    /// `unsafe extern "ABI" fn(inputs, ...) -> output`, without its binder.
    fn pointer(
        &mut self,
        parameters: ListId,
        result: TypeId,
        unsafe_: bool,
        convention: Convention,
    ) -> Result<(), &'static str> {
        if unsafe_ {
            self.push("unsafe ")?;
        }
        let abi = match convention.abi {
            Abi::Rust => None,
            Abi::RustCall => Some("rust-call"),
            Abi::C => Some("C"),
            Abi::CUnwind => Some("C-unwind"),
            Abi::Sysv64 => Some("sysv64"),
            Abi::Sysv64Unwind => Some("sysv64-unwind"),
            Abi::Unadjusted => Some("unadjusted"),
            Abi::Custom => Some("custom"),
        };
        if let Some(abi) = abi {
            self.push("extern \"")?;
            self.push(abi)?;
            self.push("\" ")?;
        }
        let facts = self.facts;
        let inputs = facts
            .types
            .list(parameters)
            .ok_or("type name has an invalid function pointer")?;
        self.binders = self
            .binders
            .checked_add(1)
            .ok_or("type name function pointer nesting overflow")?;
        let printed = self.signature(inputs, convention.variadic, result);
        self.binders = self.binders.saturating_sub(1);
        printed
    }
    /// Inputs, a C variadic tail and a result other than `()`.
    fn signature(
        &mut self,
        inputs: &[TypeId],
        variadic: bool,
        result: TypeId,
    ) -> Result<(), &'static str> {
        self.push("fn(")?;
        self.separated(inputs.iter().map(|&input| Argument::Type(input)))?;
        if variadic {
            self.push(if inputs.is_empty() { "..." } else { ", ..." })?;
        }
        self.push(")")?;
        if result != TypeId::UNIT {
            self.push(" -> ")?;
            self.ty(result)?;
        }
        Ok(())
    }
    fn binding(&self, parameter: ParameterId) -> Result<Binding, &'static str> {
        self.bindings
            .iter()
            .find(|(bound, _)| *bound == parameter)
            .map(|(_, binding)| binding.clone())
            .ok_or("type name requires a closed normalized type")
    }
    /// A parameter of a printed template is the closed argument it stands for.
    fn parameter(&mut self, parameter: ParameterId) -> Result<(), &'static str> {
        match self.binding(parameter)? {
            Binding::Argument(Argument::Type(ty)) => {
                self.with_bindings(Vec::new(), |printer| printer.ty(ty))
            }
            Binding::Text(text) => self.push(&text),
            Binding::Argument(_) => Err("type name type parameter has a different argument"),
        }
    }
    pub(super) fn separated(
        &mut self,
        arguments: impl Iterator<Item = Argument>,
    ) -> Result<(), &'static str> {
        for (index, argument) in arguments.enumerate() {
            if index != 0 {
                self.push(", ")?;
            }
            self.argument(argument)?;
        }
        Ok(())
    }
    pub(super) fn argument(&mut self, argument: Argument) -> Result<(), &'static str> {
        match argument {
            Argument::Type(ty) => self.ty(ty),
            Argument::Const(id) => self.constant(id),
            Argument::Lifetime(_) => self.push("'_"),
        }
    }
    /// An evaluated integer or `bool` const, printed without its type suffix.
    fn constant(&mut self, id: ConstId) -> Result<(), &'static str> {
        let value = match self.facts.types.const_kind(id) {
            Some(ConstKind::Value(value)) => value,
            Some(ConstKind::Parameter(parameter)) => {
                return match self.binding(parameter)? {
                    Binding::Argument(Argument::Const(id)) => {
                        self.with_bindings(Vec::new(), |printer| printer.constant(id))
                    }
                    Binding::Text(text) => self.push(&text),
                    Binding::Argument(_) => {
                        Err("type name const parameter has a different argument")
                    }
                };
            }
            _ => return Err("type name requires evaluated const arguments"),
        };
        let Some(Kind::Primitive(primitive)) = self.facts.types.kind(value.ty) else {
            return Err("type name of a non-scalar const argument is not implemented");
        };
        match (primitive, primitive.integer()) {
            (Primitive::Bool, _) => self.push(if value.bits == 0 { "false" } else { "true" }),
            (_, Some((true, width))) => {
                let shift = 128_u32.saturating_sub(u32::from(width));
                #[expect(
                    clippy::cast_possible_wrap,
                    reason = "reinterpret the two's complement bits"
                )]
                let signed = ((value.bits << shift) as i128) >> shift;
                self.number(signed)
            }
            (_, Some((false, _))) => self.number(value.bits),
            _ => Err("type name of a char or float const argument is not implemented"),
        }
    }
}
