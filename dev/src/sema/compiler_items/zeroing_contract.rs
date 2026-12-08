//! Authenticate source intrinsics for zero validity and raw storage transfers.
use super::Catalog;
use crate::{
    resolve::{body_origin::BodyOrigin, expansion::Report, model::DefId},
    sema::model::Declarations,
    support::{bindings::SourceIntrinsic, intrinsics::Intrinsic},
    types::{
        Kind, Primitive, TypeId, arguments::Argument, callable::Convention, instance::Instance,
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Operation {
    /// `assert_zero_valid::<T>()`, with its closed subject T.
    Assertion(TypeId),
    /// `write_bytes::<T>`, with its closed `*mut T` destination type.
    Fill(TypeId),
    Typed {
        pointer: TypeId,
        element: TypeId,
        write: bool,
    },
    Copy {
        intrinsic: Intrinsic,
        element: TypeId,
        pointers: [TypeId; 2],
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DeclaredOperation {
    Assertion,
    Transfer(Intrinsic),
    Typed { write: bool },
}

fn selected(kind: SourceIntrinsic) -> Option<DeclaredOperation> {
    let SourceIntrinsic::Declaration(identity) = kind else {
        return None;
    };
    match identity.name() {
        "assert_zero_valid" => Some(DeclaredOperation::Assertion),
        "read_via_copy" => Some(DeclaredOperation::Typed { write: false }),
        "write_via_move" => Some(DeclaredOperation::Typed { write: true }),
        name => Intrinsic::source_transfer(name).map(DeclaredOperation::Transfer),
    }
}
pub(crate) fn is_operation(kind: SourceIntrinsic) -> bool {
    selected(kind).is_some()
}

/// Old bring-up fixtures have no panic implementation; the source profile
/// checks the installed hook even when this instance needs no runtime call.
pub(crate) fn is_runtime_assertion(facts: &Declarations, kind: SourceIntrinsic) -> bool {
    selected(kind) == Some(DeclaredOperation::Assertion)
        && (crate::support::bringup::selected().is_none()
            || facts.source_bindings.as_deref().is_some_and(|catalog| {
                catalog
                    .role(crate::support::bindings::LangItem::PanicNounwind)
                    .ok()
                    .flatten()
                    .is_some()
            }))
}

pub(crate) struct Selection {
    definition: DefId,
    signature: TypeId,
    operation: Operation,
}
impl Selection {
    pub(crate) const fn definition(&self) -> DefId {
        self.definition
    }
    pub(crate) const fn signature(&self) -> TypeId {
        self.signature
    }
    pub(crate) const fn operation(&self) -> Operation {
        self.operation
    }
    pub(crate) const fn result(&self) -> TypeId {
        match self.operation {
            Operation::Typed {
                element,
                write: false,
                ..
            } => element,
            _ => TypeId::UNIT,
        }
    }
    /// The value types of the call, in source order.
    pub(crate) const fn inputs(&self) -> [TypeId; 3] {
        match self.operation {
            Operation::Assertion(_) => [TypeId::UNIT; 3],
            Operation::Typed {
                pointer, element, ..
            } => [pointer, element, TypeId::UNIT],
            Operation::Fill(destination) => [
                destination,
                TypeId::primitive(Primitive::U8),
                TypeId::primitive(Primitive::Usize),
            ],
            Operation::Copy {
                pointers: [source, destination],
                ..
            } => [source, destination, TypeId::primitive(Primitive::Usize)],
        }
    }
    pub(crate) fn opened_matches(&self, facts: &Declarations, signature: TypeId) -> bool {
        let inputs = self.inputs();
        let (inputs, unsafe_): (&[TypeId], _) = match self.operation {
            Operation::Assertion(_) => (&[], false),
            Operation::Typed { write, .. } => (&inputs[..1 + usize::from(write)], true),
            Operation::Fill(_) | Operation::Copy { .. } => (&inputs, true),
        };
        super::intrinsic_contracts::opened_signature_matches(
            &facts.types,
            signature,
            inputs,
            self.result(),
            unsafe_,
            Convention::RUST,
        )
    }
}

impl Catalog {
    pub(crate) fn zeroing(
        &self,
        facts: &Declarations,
        instance: Instance,
        origin: BodyOrigin,
    ) -> Result<Option<Selection>, &'static str> {
        let Some(Kind::FunctionItem {
            item,
            arguments,
            signature,
        }) = facts.types.kind(instance.ty())
        else {
            return Ok(None);
        };
        let definition = DefId(item.0);
        let declared =
            if let Some((declaration, kind, original)) = self.intrinsic_record(definition)? {
                let Some(declared) = selected(kind) else {
                    return Ok(None);
                };
                crate::sema::header_attributes::charge_source_contract_query(facts, 16)
                    .map_err(|_| "source zeroing selection work budget exhausted")?;
                if origin.source().is_none()
                    || matches!(self.bindings, super::binding_views::Bindings::Imported(_))
                {
                    return Err("source zeroing provenance requires its wider transport profile");
                }
                let function = facts
                    .function_indices
                    .get(&definition)
                    .and_then(|&index| facts.functions.get(index))
                    .ok_or("source zeroing requires its completed actual function")?;
                if declaration.parent.is_some()
                    || function.definition != definition
                    || function.node != declaration.origin
                    || function.signature != original
                    || function.body.is_some()
                {
                    return Err("source zeroing requires its own bodyless declaration");
                }
                declared
            } else if let Some(imported) = self.imported_declared_intrinsic(definition) {
                let Some(declared) = selected(imported.kind) else {
                    return Ok(None);
                };
                let actual = facts
                    .declaration_header(definition)?
                    .ok_or("imported zeroing lost its canonical declaration")?;
                if actual.declaration != imported.origin
                    || actual.signature != imported.signature
                    || actual.body.is_some()
                {
                    return Err("imported zeroing requires its own bodyless declaration");
                }
                declared
            } else {
                return Ok(None);
            };
        let mut args = facts
            .types
            .arguments(arguments)
            .ok_or("source zeroing has invalid instance arguments")?;
        let (Some(Argument::Type(subject)), None) = (args.next(), args.next()) else {
            return Err("source zeroing requires its one type argument");
        };
        if facts.types.contains_parameters(subject) != Some(false) {
            return Err("source zeroing requires a closed type");
        }
        let operation = match declared {
            DeclaredOperation::Assertion => Operation::Assertion(subject),
            DeclaredOperation::Typed { write } => typed(facts, signature, subject, write)?,
            DeclaredOperation::Transfer(intrinsic) => {
                transfer(facts, signature, subject, intrinsic)?
            }
        };
        let selection = Selection {
            definition,
            signature,
            operation,
        };
        if !selection.opened_matches(facts, signature) {
            return Err("source zeroing changed its exact Rust signature");
        }
        Ok(Some(selection))
    }
    pub(crate) fn require_zeroing_report(
        &self,
        report: &Report,
        facts: &Declarations,
        selection: &Selection,
    ) -> Result<(), &'static str> {
        self.require_provider_report(report)?;
        let kind = if let Some((_, kind, _)) = self.intrinsic_record(selection.definition)? {
            kind
        } else if let Some(imported) = self.imported_declared_intrinsic(selection.definition) {
            imported.kind
        } else {
            return Err("source zeroing lost its attributed declaration");
        };
        let declared = match selection.operation {
            Operation::Assertion(_) => DeclaredOperation::Assertion,
            Operation::Fill(_) => DeclaredOperation::Transfer(Intrinsic::WriteBytes),
            Operation::Copy { intrinsic, .. } => DeclaredOperation::Transfer(intrinsic),
            Operation::Typed { write, .. } => DeclaredOperation::Typed { write },
        };
        if selected(kind) != Some(declared) || !facts.is_const_function(selection.definition) {
            return Err("source zeroing requires its actual compile-time declaration");
        }
        Ok(())
    }
}

fn typed(
    facts: &Declarations,
    signature: TypeId,
    element: TypeId,
    write: bool,
) -> Result<Operation, &'static str> {
    let Some(Kind::Function { parameters, .. }) = facts.types.kind(signature) else {
        return Err("source typed transfer has no function signature");
    };
    let Some(&pointer) = facts.types.list(parameters).and_then(<[TypeId]>::first) else {
        return Err("source typed transfer has no object pointer");
    };
    if !matches!(facts.types.kind(pointer), Some(Kind::Pointer { mutable, pointee })
        if mutable == write && pointee == element)
    {
        return Err("source typed transfer changed its actual object pointer");
    }
    Ok(Operation::Typed {
        pointer,
        element,
        write,
    })
}

fn transfer(
    facts: &Declarations,
    signature: TypeId,
    element: TypeId,
    intrinsic: Intrinsic,
) -> Result<Operation, &'static str> {
    let Some(Kind::Function { parameters, .. }) = facts.types.kind(signature) else {
        return Err("source memory transfer has no function signature");
    };
    let Some(&[first, second, _]) = facts.types.list(parameters) else {
        return Err("source memory transfer requires three parameters");
    };
    let destination = if intrinsic.is_fill() { first } else { second };
    if !matches!(facts.types.kind(destination), Some(Kind::Pointer { mutable: true, pointee }) if pointee == element)
    {
        return Err("source memory transfer changed its mutable destination type");
    }
    if intrinsic.is_fill() {
        return Ok(Operation::Fill(destination));
    }
    if !matches!(facts.types.kind(first), Some(Kind::Pointer { mutable: false, pointee }) if pointee == element)
    {
        return Err("source memory transfer changed its shared source type");
    }
    Ok(Operation::Copy {
        intrinsic,
        element,
        pointers: [first, destination],
    })
}
