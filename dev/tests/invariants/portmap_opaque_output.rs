use super::{
    Bindings, Execution, Kind, RegionId, Store, TypeId, bind_callable_counted, execution_bindings,
};
use crate::types::{Primitive, callable::Convention, closure::CallKind, copy, opaque};

#[test]
fn callable_outputs_match_opaque_ports_absent_from_the_storage_head() -> Result<(), &'static str> {
    let mut types = Store::default();
    let opaque = types.declare_opaque(opaque::Declaration {
        trait_result: false,
        sized: true,
        copies: copy::Properties::default(),
    })?;
    let input_ports = [RegionId::bound(0, 0)?, RegionId::bound(0, 1)?];
    let caller_ports = [RegionId::bound(0, 4)?, RegionId::STATIC];
    let formal = types.intern_regions(&input_ports)?;
    let actual = types.intern_regions(&caller_ports)?;
    let formal = types.intern(Kind::Opaque(opaque, formal))?;
    let actual = types.intern(Kind::Opaque(opaque, actual))?;
    let storage = TypeId::primitive(Primitive::U8);
    types.publish_storage_head(formal, storage)?;
    types.publish_storage_head(actual, storage)?;

    let parameters = types.intern_list(&[TypeId::UNIT])?;
    let signature = types.intern(Kind::Function {
        parameters,
        result: formal,
        bound_regions: 2,
        unsafe_: false,
        convention: Convention::RUST,
    })?;
    let closure = Execution {
        self_ty: TypeId::UNIT,
        signature,
        universals: 2,
        receiver: CallKind::Shared,
    };
    let (binding, _) = bind_callable_counted(&types, closure, TypeId::UNIT, TypeId::UNIT, actual)?;
    assert_ports(&binding, caller_ports);
    let invocation = types.intern(Kind::Function {
        parameters,
        result: actual,
        bound_regions: 0,
        unsafe_: false,
        convention: Convention::RUST,
    })?;
    assert_ports(
        &execution_bindings(&types, closure, invocation)?,
        caller_ports,
    );
    Ok(())
}

fn assert_ports(binding: &Bindings, caller_ports: [RegionId; 2]) {
    assert_eq!(binding.slots.len(), caller_ports.len());
    for (source, caller) in (0_u16..).zip(caller_ports) {
        assert_eq!(binding.slots.get(&source), Some(&caller));
    }
    assert!(binding.equalities.is_empty());
}
