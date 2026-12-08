//! A wrapper interface admits only catalogued external Self lifetime premises.
use super::*;
use crate::{
    support::call_traits::CallTrait,
    types::{
        GenericArgs, Kind, TypeId, callable::Convention, closure::CallKind, copy,
        instance::Instance, opaque,
    },
};
type Result<T = ()> = std::result::Result<T, &'static str>;
fn reference(types: &mut Store, region: RegionId, referent: TypeId) -> Result<TypeId> {
    types.intern(Kind::Reference {
        region,
        referent,
        mutable: false,
    })
}
fn function(types: &mut Store, inputs: &[TypeId], result: TypeId, count: u32) -> Result<TypeId> {
    let parameters = types.intern_list(inputs)?;
    types.intern(Kind::Function {
        parameters,
        result,
        bound_regions: count,
        unsafe_: false,
        convention: Convention::RUST,
    })
}
fn fixture() -> Result<(Store, Execution, Adapter)> {
    fixture_with_result(false)
}
fn fixture_with_result(captured_output: bool) -> Result<(Store, Execution, Adapter)> {
    let mut types = Store::default();
    let identity = types.declare_closure(CallKind::Shared)?;
    let input = reference(&mut types, RegionId::bound(0, 0)?, TypeId::UNIT)?;
    let (public_result, result) = if captured_output {
        let declaration = types.declare_opaque(opaque::Declaration {
            trait_result: false,
            sized: true,
            copies: copy::Properties::default(),
        })?;
        let nested = types.intern_regions(&[RegionId::bound(1, 2)?])?;
        let opened = types.intern_regions(&[RegionId::bound(0, 2)?])?;
        let public = types.intern(Kind::Opaque(declaration, nested))?;
        let opened = types.intern(Kind::Opaque(declaration, opened))?;
        types.publish_storage_head(public, TypeId::UNIT)?;
        types.publish_storage_head(opened, TypeId::UNIT)?;
        (public, opened)
    } else {
        (TypeId::UNIT, TypeId::UNIT)
    };
    let public = function(&mut types, &[input], public_result, 1)?;
    let external = reference(&mut types, RegionId::bound(0, 1)?, TypeId::UNIT)?;
    let fields = types.intern_list(&[external])?;
    let environment = types.intern(Kind::Tuple(fields))?;
    let self_ty = types.intern(Kind::Closure {
        identity,
        signature: public,
        environment,
        arguments: GenericArgs::EMPTY,
    })?;
    let receiver = reference(&mut types, RegionId::bound(0, 3)?, self_ty)?;
    let signature = function(&mut types, &[receiver, input], result, 4)?;
    let execution = Execution {
        self_ty,
        signature,
        universals: 4,
        receiver: CallKind::Shared,
    };
    let adapter = Adapter::new(
        &types,
        Instance::closure(&types, self_ty)?,
        CallTrait::FnOnce,
    )?;
    Ok((types, execution, adapter))
}
#[test]
fn wrapper_premises_retain_outer_ports_named_only_by_opaque_output() -> Result {
    let (types, execution, adapter) = fixture_with_result(true)?;
    let source = RegionId::bound(0, 2)?;
    let declared = [(source, RegionId::STATIC)];
    let (mapped, _) = caller_conditions(&types, execution, 3, adapter, &declared)?;
    assert_eq!(mapped, declared);
    let local = [(RegionId::bound(0, 0)?, source)];
    assert!(caller_conditions(&types, execution, 3, adapter, &local).is_err());
    Ok(())
}
#[test]
fn wrapper_premises_exclude_public_receiver_private_and_unused_slots() -> Result {
    let (types, execution, adapter) = fixture()?;
    let external = RegionId::bound(0, 1)?;
    let declared = [(external, RegionId::STATIC), (RegionId::STATIC, external)];
    let (mapped, _) = caller_conditions(&types, execution, 3, adapter, &declared)?;
    assert_eq!(mapped, declared);
    let private = RegionId::bound(0, 2)?;
    let conditions = [
        (private, external),
        (external, private),
        (private, RegionId::STATIC),
    ];
    let (mapped, _) = caller_conditions(&types, execution, 3, adapter, &conditions)?;
    assert_eq!(
        mapped,
        [
            (external, external),
            (external, external),
            (external, RegionId::STATIC)
        ]
    );
    for invalid in [
        RegionId::bound(0, 0)?,
        RegionId::bound(0, 2)?,
        RegionId::bound(0, 3)?,
        RegionId::bound(1, 1)?,
        RegionId(1),
    ] {
        assert!(caller_conditions(&types, execution, 3, adapter, &[(invalid, external)]).is_err());
        assert!(caller_conditions(&types, execution, 3, adapter, &[(external, invalid)]).is_err());
    }
    Ok(())
}
#[test]
fn wrapper_contract_cannot_inject_or_replace_declared_premises() -> Result {
    let (types, execution, adapter) = fixture()?;
    let source = crate::resolve::unit::NodeKey {
        file: crate::support::source::FileId(0),
        node: crate::syntax::ast::NodeId::new(0),
    };
    let pair = (RegionId::bound(0, 1)?, RegionId::STATIC);
    let required = Requirements(vec![pair]);
    let mut contract = super::super::contract(source.into(), adapter, execution);
    assert!(required.validate(&contract).is_err());
    contract.assumptions.push(pair);
    required.validate(&contract)?;
    assert!(Requirements(Vec::new()).validate(&contract).is_err());
    contract.assumptions.push((RegionId(1), RegionId::STATIC));
    assert!(required.validate(&contract).is_err());
    contract.assumptions = vec![(pair.1, pair.0)];
    assert!(required.validate(&contract).is_err());
    contract.assumptions = vec![pair];
    let input = Requirements(vec![pair]);
    input.validate(&contract)?;
    assert!(caller_conditions(&types, execution, 3, adapter, &[(RegionId(1), pair.1)]).is_err());
    // A source catalog's own Copy carrier adds no interface premise; a pending
    // predicate in that carrier still does.
    let mut carrier = crate::body::regions::BuiltinRequirements::empty();
    contract.builtins = Some(std::sync::Arc::new(carrier.clone()));
    input.validate(&contract)?;
    carrier.predicates.push((
        crate::body::ir::ProofSite::Source(source),
        crate::types::parameters::predicates::Predicate {
            ty: TypeId::UNIT,
            bound: crate::types::parameters::predicates::Bound::Copy,
        },
    ));
    contract.builtins = Some(std::sync::Arc::new(carrier));
    assert!(input.validate(&contract).is_err());
    Ok(())
}
