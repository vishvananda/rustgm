//! Derive physical resumption inputs from the selected source protocol.
use crate::{
    body::ir::Owner,
    resolve::model::DefId,
    sema::{
        dispatch::GeneratorMethod,
        members::{FieldId, VariantId},
        model::Declarations,
        nested_outputs::{GeneratorProtocol, ResumableBody},
    },
    types::{
        ItemId, Kind, ListId, RegionId, Store, TypeId, arguments::Argument, substitute::Bound,
    },
};

pub(super) struct Interface {
    pub(super) owner: Owner,
    pub(super) signature: TypeId,
    pub(super) receiver: Receiver,
    pub(super) execution: TypeId,
    pub(super) result: TypeId,
    pub(super) yielded: VariantId,
    pub(super) complete: VariantId,
    pub(super) returned: TypeId,
    pub(super) resume: Option<TypeId>,
}

#[derive(Clone, Copy)]
pub(super) struct Receiver {
    pub(super) ty: TypeId,
    pub(super) pointer: TypeId,
    pub(super) subject: TypeId,
    pub(super) field: Option<FieldId>,
    pub(super) region: RegionId,
}

impl Interface {
    pub(super) fn new(
        facts: &mut Declarations,
        selected: GeneratorMethod,
    ) -> Result<Self, &'static str> {
        let Some(Kind::FunctionItem {
            item: selected_item,
            signature,
            ..
        }) = facts.types.kind(selected.instance().ty())
        else {
            return Err("generator next lost its actual source method");
        };
        let block = facts
            .generated_resumable(selected.generator())
            .ok_or("resumption lost its checked result family")?;
        let Protocol {
            method: definition,
            state,
            yielded,
            complete,
            item,
            returned,
            resume,
            pin,
        } = protocol(block);
        if selected_item.0 != definition.0 {
            return Err("resumption changed its required declaration");
        }
        let Some(Kind::Function {
            parameters,
            convention,
            unsafe_,
            bound_regions: 1,
            ..
        }) = facts.types.kind(signature)
        else {
            return Err("generator next lost its actual lifetime binder");
        };
        let receiver = receiver(facts, selected, parameters, resume, pin)?;
        let payloads = [Argument::Type(item), Argument::Type(returned)];
        let args = facts
            .types
            .intern_arguments(&payloads[..=usize::from(resume.is_some())])?;
        let result = facts.types.intern(Kind::Adt(state, args))?;
        let mut inputs = vec![receiver.ty];
        inputs.extend(resume);
        let parameters = facts.types.intern_list(&inputs)?;
        let execution = facts.types.intern(Kind::Function {
            bound_regions: 1,
            parameters,
            result,
            unsafe_,
            convention,
        })?;
        let owner = Owner::Function {
            definition,
            signature,
            execution: Some(execution),
        };
        Ok(Self {
            owner,
            signature,
            receiver,
            execution,
            result,
            yielded,
            complete,
            returned,
            resume,
        })
    }
}

type Pin = (ItemId, FieldId);

struct Protocol {
    method: DefId,
    state: ItemId,
    yielded: VariantId,
    complete: VariantId,
    item: TypeId,
    returned: TypeId,
    resume: Option<TypeId>,
    pin: Option<Pin>,
}

fn protocol(block: &ResumableBody) -> Protocol {
    match block.protocol {
        GeneratorProtocol::Iterator(output) => Protocol {
            method: output.next,
            state: output.option,
            yielded: output.some,
            complete: output.none,
            item: block.item,
            returned: TypeId::UNIT,
            resume: None,
            pin: None,
        },
        GeneratorProtocol::Coroutine {
            output,
            resume,
            returned,
        } => Protocol {
            method: output.resume,
            state: output.state,
            yielded: output.yielded,
            complete: output.complete,
            item: block.item,
            returned,
            resume: Some(resume),
            pin: Some((output.pin, output.pin_field)),
        },
    }
}

fn receiver(
    facts: &mut Declarations,
    selected: GeneratorMethod,
    parameters: ListId,
    resume: Option<TypeId>,
    pin: Option<Pin>,
) -> Result<Receiver, &'static str> {
    let parameters = facts
        .types
        .list(parameters)
        .ok_or("resumption lost its actual parameters")?;
    let (&receiver, rest) = parameters
        .split_first()
        .ok_or("resumption lost its actual receiver")?;
    if rest.iter().copied().ne(resume) {
        return Err("resumption lost its actual resume input");
    }
    let ty = Bound::universals(0).apply(&mut facts.types, receiver)?;
    let (pointer, field) = if let Some((pin, field)) = pin {
        let Some(Kind::Adt(owner, args)) = facts.types.kind(ty) else {
            return Err("coroutine execution requires its checked Pin receiver");
        };
        let pointer = pin_pointer(&facts.types, args)
            .ok_or("coroutine Pin receiver lost its pointer argument")?;
        if owner != pin {
            return Err("coroutine execution changed its actual Pin declaration");
        }
        (pointer, Some(field))
    } else {
        (ty, None)
    };
    let Some(Kind::Reference {
        region,
        mutable: true,
        referent,
    }) = facts.types.kind(pointer)
    else {
        return Err("resumption lost its unique frame pointer");
    };
    if facts.types.storage_head(referent)? != facts.types.storage_head(selected.generator())? {
        return Err("resumption receiver changed frame type");
    }
    Ok(Receiver {
        ty,
        pointer,
        subject: referent,
        field,
        region,
    })
}

pub(super) fn receiver_matches(types: &Store, signature: TypeId, actual: TypeId) -> bool {
    let Some(Kind::Function { parameters, .. }) = types.kind(signature) else {
        return false;
    };
    let Some(&public) = types
        .list(parameters)
        .and_then(|parameters| parameters.first())
    else {
        return false;
    };
    let pointers = match (types.kind(public), types.kind(actual)) {
        (Some(Kind::Adt(pin, arguments)), Some(Kind::Adt(owner, opened))) if owner == pin => {
            pin_pointer(types, arguments).zip(pin_pointer(types, opened))
        }
        (Some(Kind::Reference { .. }), Some(Kind::Reference { .. })) => Some((public, actual)),
        _ => return false,
    };
    pointers.is_some_and(|(public, actual)| {
        matches!((types.kind(public), types.kind(actual)),
            (Some(Kind::Reference { referent: declared, mutable: true, .. }),
             Some(Kind::Reference { referent: opened, mutable: true, .. })) if declared == opened)
    })
}

fn pin_pointer(types: &Store, arguments: crate::types::GenericArgs) -> Option<TypeId> {
    let mut arguments = types.arguments(arguments)?;
    match (arguments.next(), arguments.next()) {
        (Some(Argument::Type(pointer)), None) => Some(pointer),
        _ => None,
    }
}
