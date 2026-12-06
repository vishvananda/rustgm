//! The actual await operand and result reach the deferred ownership proof.
use super::{Result, checks, source};
use rustgm::{
    abi::layout::Layouts,
    body::ir::{Action, Body, Owner, Place, Rvalue, ValueId},
    borrow::templates::Checked,
    expand::config::Config,
    resolve::{
        expansion::Report,
        load::{InputFile, Sources},
        model::DefId,
    },
    sema::model::Declarations,
    support::source::SourceFile,
    types::{Kind, Primitive, TypeId, arguments::Argument},
};
use std::path::Path;

struct AwaitFixture;

impl Sources for AwaitFixture {
    fn read(&mut self, path: &Path) -> std::result::Result<Option<InputFile>, String> {
        if path.file_name().is_none_or(|name| name != "fixture.rs") {
            return Ok(None);
        }
        let module = source::fixture("pa43/tests/spec/await-typing/fixture.rs")
            .map_err(|error| error.to_string())?;
        Ok(Some(InputFile {
            identity: path.into(),
            path: path.into(),
            source: SourceFile::new(module.into_bytes())?,
        }))
    }
}

#[test]
fn deferred_await_keeps_the_conversion_and_the_authored_ready_value() -> Result {
    let text = source::fixture("pa43/tests/spec/await-typing/body.rs")?;
    let report = source::source_provider_with_sources(
        &text,
        "await_body",
        &Config::default(),
        &mut AwaitFixture,
    )?;
    let rustgm::pipeline::Analysis {
        mut facts,
        prepared,
    } = rustgm::pipeline::analyze_source(&report)?;
    let (templates, inputs) = checks::prepare(&report, &mut facts)?;
    let body = &templates
        .bodies
        .iter()
        .find(|template| matches!(template.body.owner, Owner::AsyncBody { .. }))
        .ok_or("missing deferred async body")?
        .body;
    let (index, future, ty) = body
        .values
        .iter()
        .enumerate()
        .find_map(|(index, value)| match value.kind {
            Rvalue::Await { future, .. } => Some((index, future, value.ty)),
            _ => None,
        })
        .ok_or("missing actual suspension value")?;
    assert_eq!(ty, TypeId::primitive(Primitive::U16));
    assert!((future.0 as usize) < index);
    let Rvalue::Call { callee, .. } = body.values[future.0 as usize].kind else {
        return Err("await lost the selected conversion call".into());
    };
    let Rvalue::Function(item) = body.values[callee.0 as usize].kind else {
        return Err("await conversion is not a selected method".into());
    };
    assert_eq!(
        report
            .package
            .names
            .get(report.resolution.definitions[item.0 as usize].name),
        "into_future"
    );
    let awaited = ValueId(u32::try_from(index)?);
    assert!(body.statements.iter().any(|statement| {
        matches!(statement.action, Action::Store { value, .. } if value == awaited)
    }));
    let Owner::AsyncBody {
        identity,
        future: outer,
        ..
    } = body.owner
    else {
        return Err("await lost its deferred owner".into());
    };
    let checked = checks::verify(&facts, &templates, inputs)?;
    let Some([point]) = checked.await_points(identity) else {
        return Err("expected one reachable suspension point".into());
    };
    assert_eq!(point.result, awaited);
    assert_eq!(point.future, future);
    let mut layouts = Layouts::default();
    let pending = layouts.demand(&facts.types, &facts.aggregates, outer);
    assert!(
        pending.is_err_and(
            |error| error.message == "future layout requires its checked suspension frame"
        )
    );
    assert!(layouts.get(outer).is_none());
    let [Place::Local(saved)] = *point.live_after else {
        return Err("await must save only the local read after resumption".into());
    };
    let name = body.locals[saved.0 as usize]
        .definition
        .ok_or("saved local has no definition")?;
    assert_eq!(
        report
            .package
            .names
            .get(report.resolution.definitions[name.0 as usize].name),
        "saved"
    );
    let observed_fields = [
        TypeId::primitive(Primitive::U8),
        body.locals[0].ty,
        body.locals[1].ty,
        body.values[future.0 as usize].ty,
        body.locals[saved.0 as usize].ty,
    ];
    assert_poll_application(&report, &mut facts, &checked, outer, body, awaited)?;
    rustgm::lower::instances::inspect_prepared(&report, &mut facts, prepared, |facts, _| {
        assert_storage(facts, &mut layouts, outer, &observed_fields)
    })??;
    Ok(())
}

fn assert_poll_application(
    report: &Report,
    facts: &mut Declarations,
    checked: &Checked<'_>,
    outer: TypeId,
    original: &Body,
    awaited: ValueId,
) -> Result {
    let method = poll_method(facts, original, awaited)?;
    let application = rustgm::pipeline::future_application(report, facts, checked, outer)?;
    let selected = poll_method(facts, application.body(), awaited)?;
    assert_ne!(
        method, selected,
        "await poll must dispatch to the actual implementation"
    );
    assert_eq!(
        report
            .package
            .names
            .get(report.resolution.definitions[selected.0 as usize].name),
        "poll"
    );
    Ok(())
}

fn poll_method(facts: &Declarations, body: &Body, awaited: ValueId) -> Result<DefId> {
    let Rvalue::Await {
        future,
        poll,
        signature,
        ..
    } = body.values[awaited.0 as usize].kind
    else {
        return Err("missing checked await operation".into());
    };
    let Rvalue::Function(method) = body.values[poll.0 as usize].kind else {
        return Err("await poll lost its callable value".into());
    };
    let Some(Kind::Function {
        bound_regions: 0,
        parameters,
        ..
    }) = facts.types.kind(signature)
    else {
        return Err("await lost its opened poll signature".into());
    };
    let Some(&[receiver, _]) = facts.types.list(parameters) else {
        return Err("await poll lost its receiver and context".into());
    };
    let Some(Kind::Adt(_, arguments)) = facts.types.kind(receiver) else {
        return Err("await poll lost its Pin receiver".into());
    };
    let Some(Argument::Type(pointer)) = facts
        .types
        .arguments(arguments)
        .and_then(|mut arguments| arguments.next())
    else {
        return Err("await poll lost its receiver pointer".into());
    };
    assert!(
        matches!(facts.types.kind(pointer), Some(Kind::Reference { mutable: true, referent, .. }) if referent == body.values[future.0 as usize].ty)
    );
    Ok(method)
}

fn assert_storage(
    facts: &Declarations,
    layouts: &mut Layouts,
    future: TypeId,
    fields: &[TypeId],
) -> Result {
    let id = layouts.demand(&facts.types, &facts.aggregates, future)?;
    let layout = layouts.at(id).ok_or("missing sealed suspension layout")?;
    let [variant] = layouts.variants(layout) else {
        return Err("future requires one physical storage layout".into());
    };
    assert_eq!(facts.types.list(variant.fields), Some(fields));
    assert!(layout.inhabited);
    Ok(())
}
