//! Observe v14 declaration admission without forming a writable interface.
use super::{BodyTransport, CrateIdentity, Declarations, DefId, ExportMode, Report, Stage, s};
use crate::{
    resolve::{model::Definition, package::Error},
    support::bindings::LangItem,
};

/// The real v14 declaration and nominal shape gates that need no exported rows.
pub struct DeclCensus {
    pub checked: usize,
    /// Graph-wide publication failures observed before visiting individual declarations.
    pub preflight: Vec<Error>,
    pub refused: Vec<DeclFailure>,
}
pub struct DeclFailure {
    pub declaration: u32,
    pub kind: &'static str,
    pub path: String,
    pub diagnostic: Error,
}
impl DeclCensus {
    pub(crate) fn collect(
        report: &Report,
        facts: &Declarations,
        identity: &CrateIdentity,
        mut preflight: Vec<Error>,
    ) -> Result<(Self, Stage), &'static str> {
        let mode = ExportMode::CompilerOperations;
        let mut stage = if report.package.has_guests() {
            super::require_provider_identity(report, identity)?;
            if let Err(message) =
                super::require_export_mode(report, facts, identity, mode, true, false)
            {
                preflight.push(Error::unlocated(message));
            }
            Stage::admission_draft(report, facts, mode, BodyTransport::Nodes)?
        } else {
            Stage::header_draft(report, facts, identity, mode, BodyTransport::Nodes)?
        };
        let mut census = Self {
            checked: 0,
            preflight,
            refused: Vec::new(),
        };
        let primitives = stage.referenced_primitives(report)?;
        for (index, definition) in report.resolution.definitions.iter().enumerate() {
            stage.charge(1)?;
            let id =
                DefId(u32::try_from(index).map_err(|_| "source declaration identity overflow")?);
            let exported = stage.exported_kind(report, facts, id, mode, &primitives);
            if let Some(function) = facts
                .function_indices
                .get(&id)
                .and_then(|&index| facts.functions.get(index))
            {
                named_callable(
                    facts,
                    report,
                    definition,
                    function.signature,
                    matches!(exported, Ok(Some(_))),
                );
            }
            let result = exported.and_then(|kind| match kind {
                Some(s::DefinitionKind::Struct | s::DefinitionKind::Enum) => {
                    stage.charge(1)?;
                    stage.nominal_shape(report, facts, id).map(drop)
                }
                _ => Ok(()),
            });
            census.checked += 1;
            if let Err(message) = result {
                // The same work ledger remains sticky after a failed admission.
                stage.charge(0)?;
                census.refuse(&mut stage, failure(report, id, definition, message))?;
            }
        }
        let roles = facts
            .source_bindings
            .as_deref()
            .ok_or("source role census has no completed catalog")?;
        for role in LangItem::ALL {
            stage.charge(1)?;
            let Some(declaration) = roles.language(role) else {
                continue;
            };
            if let Err(message) = stage.admitted_role(report, facts, role) {
                stage.charge(0)?;
                let id = declaration.definition;
                let mut refusal = failure(
                    report,
                    id,
                    &report.resolution.definitions[id.0 as usize],
                    message,
                );
                refusal.kind = "language-role";
                census.refuse(&mut stage, refusal)?;
            }
        }
        Ok((census, stage))
    }
    fn refuse(&mut self, stage: &mut Stage, failure: DeclFailure) -> Result<(), &'static str> {
        let bytes = failure
            .path
            .len()
            .saturating_add(failure.diagnostic.message.len())
            .saturating_add(2 * size_of::<DeclFailure>());
        stage.reserve(bytes)?;
        self.refused.push(failure);
        Ok(())
    }
}

fn failure(
    report: &Report,
    id: DefId,
    definition: &Definition,
    message: &'static str,
) -> DeclFailure {
    let diagnostic = definition.node.map_or_else(
        || Error::unlocated(message),
        |key| report.diagnostic(Declarations::error(report, key, message)),
    );
    let package = &report.package;
    let mut module = Some(report.resolution.scopes[definition.scope.0 as usize].module);
    let mut names = vec![package.names.get(definition.name)];
    while let Some(index) = module {
        let current = &package.modules[index.0 as usize];
        names.push(package.names.get(current.name));
        module = current.parent;
    }
    names.reverse();
    DeclFailure {
        declaration: id.0,
        kind: definition.kind.name(),
        path: names.join("::"),
        diagnostic,
    }
}

fn named_callable(
    facts: &Declarations,
    report: &Report,
    definition: &Definition,
    signature: crate::types::TypeId,
    admitted: bool,
) {
    use crate::types::{Kind, callable::Abi};
    let Some(Kind::Function {
        convention,
        parameters,
        result,
        ..
    }) = facts.types.kind(signature)
    else {
        return;
    };
    let label = report.package.names.get(definition.name);
    let observe = |site: &str, abi: Abi, variadic: bool| {
        if matches!(abi, Abi::Sysv64 | Abi::Sysv64Unwind) {
            eprintln!(
                "named-abi-census\t{label}\t{site}\t{}\t{variadic}\t{admitted}",
                abi.source_name()
            );
        }
    };
    observe("direct", convention.abi, convention.variadic);
    let arguments = facts.types.list(parameters).into_iter().flatten().copied();
    for ty in arguments.chain([result]) {
        if let Some(Kind::Function { convention, .. }) = facts.types.kind(ty) {
            observe("pointer", convention.abi, convention.variadic);
        }
    }
}
