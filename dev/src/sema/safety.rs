//! Lexical lint policy is independent of unsafe permission and item boundaries.
use crate::resolve::{
    expansion::Report,
    package::{Error, ModuleId},
    unit::NodeKey,
};
#[cfg(test)]
#[path = "../../tests/invariants/capped_diagnostics.rs"]
mod cap_tests;

pub(super) use crate::resolve::lint_policy::Level;
use crate::resolve::lint_policy::{
    Policy,
    producer::{Producer, Tail},
};
/// Actual retained-policy work; absent policies allocate no node table.
#[derive(Clone, Copy, Default)]
pub struct Work {
    pub attributes: usize,
    pub entries: usize,
    pub nodes: usize,
    pub edges: usize,
    pub retained_nodes: usize,
}
pub(super) struct Policies {
    nodes: Option<Vec<Vec<u32>>>,
    rows: Vec<Row>,
    pub(super) progress: Option<Box<crate::resolve::lint_policy::Progress>>,
    unreachable_denials: bool,
    cap: crate::support::diagnostics::LintCap,
    work: Work,
}
impl Default for Policies {
    fn default() -> Self {
        Self {
            nodes: None,
            rows: Vec::new(),
            progress: None,
            unreachable_denials: true,
            cap: crate::support::diagnostics::LintCap::Uncapped,
            work: Work::default(),
        }
    }
}
#[derive(Clone, Copy)]
pub(super) enum Completion {
    Whole,
    Function(crate::resolve::model::DefId),
    Initializer(crate::resolve::model::DefId),
    Declaration,
}
struct Row {
    policy: Policy,
    completion: Completion,
}
impl Policies {
    fn for_request(report: &Report) -> Self {
        let cap = report.package.lint_cap();
        Self {
            cap,
            unreachable_denials: !cap.suppresses_lints(),
            ..Self::default()
        }
    }
    fn require_context(&self, report: &Report) -> Result<(), Error> {
        if self.cap != report.package.lint_cap() {
            return Err(Error::unlocated(
                "semantic lint request changed its actual compilation cap",
            ));
        }
        let key = NodeKey {
            file: root_file(report),
            node: report.package.modules[0].root,
        };
        if let Some(producer) = report.lint_producer() {
            producer.validate_cap(&report.package, key)?;
            if let Some(progress) = self.progress.as_deref() {
                producer.validate_progress(progress, key)?;
            }
        } else if self.progress.is_some() {
            return Err(Error::unlocated(
                "semantic lint request lost its actual producer",
            ));
        }
        Ok(())
    }
    #[cfg(test)]
    fn retained_storage(&self) -> (usize, usize, usize) {
        self.nodes.as_ref().map_or((0, 0, 0), |files| {
            let (len, capacity) = files.iter().fold((0, 0), |(len, capacity), nodes| {
                (len + nodes.len(), capacity + nodes.capacity())
            });
            (len, capacity, files.capacity() * size_of::<Vec<u32>>())
        })
    }
    pub(super) fn analyze(
        report: &Report,
        progress: Option<Box<crate::resolve::lint_policy::Progress>>,
    ) -> Result<Self, Error> {
        if let Some(removals) = report.removed_functions() {
            removals.validate(report)?;
        }
        let mut policies = Self::for_request(report);
        let producer = report.lint_producer();
        let (attributes, entries, has_changes) = if let Some(producer) = producer {
            let summary = producer.validate(&report.package)?;
            producer.validate_suggestions(report)?;
            summary
        } else {
            for (file, unit) in report.package.units.iter().enumerate() {
                if unit.include_context.is_some() {
                    continue;
                }
                if let Some(owner) = unit.configured.owners.iter().find(|owner| {
                    owner.enabled
                        && unit.configured.active.get(owner.node.get() as usize) == Some(&true)
                        && !owner.attributes.is_empty()
                }) {
                    return Err(Error::at(
                        crate::resolve::unit::FileId(u32::try_from(file).map_err(|_| {
                            Error::at(root_file(report), 0, "lint source file index overflow")
                        })?),
                        unit.configured.ast.node(owner.node).span.start,
                        "active lint source owner has no producer",
                    ));
                }
            }
            (0, 0, false)
        };
        let key = NodeKey {
            file: root_file(report),
            node: report.package.modules[0].root,
        };
        policies.progress = if let Some(producer) = producer {
            if let Some(progress) = progress {
                producer.validate_progress(&progress, key)?;
                Some(progress)
            } else {
                producer.new_progress(key)?
            }
        } else if progress.is_some() {
            return Err(Error::at(
                key.file,
                0,
                "lint request lost its source producer",
            ));
        } else {
            None
        };
        policies.work.attributes = attributes;
        policies.work.entries = entries;
        if !has_changes {
            return Ok(policies);
        }
        policies.work.retained_nodes = report
            .package
            .units
            .iter()
            .filter(|unit| unit.include_context.is_none())
            .map(|unit| unit.configured.ast.nodes.len())
            .sum();
        if let Some(producer) = producer {
            let growth = crate::support::retained::Growth::vector::<Row>(0, 0, 1);
            producer.diagnostic_payload(
                key,
                policies.work.retained_nodes.saturating_add(growth.work),
                policies
                    .work
                    .retained_nodes
                    .saturating_mul(size_of::<u32>())
                    .saturating_add(
                        report
                            .package
                            .units
                            .len()
                            .saturating_mul(size_of::<Vec<u32>>()),
                    )
                    .saturating_add(growth.bytes),
            )?;
        }
        let mut nodes: Vec<_> = report
            .package
            .units
            .iter()
            .map(|unit| {
                if unit.include_context.is_some() {
                    Vec::new()
                } else {
                    vec![0; unit.configured.ast.nodes.len()]
                }
            })
            .collect();
        policies.rows.push(Row {
            policy: Policy::default().capped(policies.cap),
            completion: Completion::Whole,
        });
        policies.walk(report, producer, &mut nodes)?;
        policies.nodes = Some(nodes);
        Ok(policies)
    }
    fn walk(
        &mut self,
        report: &Report,
        producer: Option<&Producer>,
        nodes: &mut [Vec<u32>],
    ) -> Result<(), Error> {
        let package = &report.package;
        let root = &package.modules[0];
        // Each bring-up guest crate is a further root with its own policy.
        let mut work: Vec<_> = package
            .crate_roots()
            .map(|(module, key)| (module, key, 0_u32, None::<Tail>, Completion::Whole))
            .collect();
        let mut children = Vec::new();
        let budget = self
            .work
            .retained_nodes
            .checked_mul(2)
            .and_then(|n| n.checked_add(package.modules.len()))
            .ok_or_else(|| Error::at(root.file, 0, "safety policy work budget overflow"))?;
        while let Some((module, key, mut row, mut tail, mut completion)) = work.pop() {
            self.work.nodes += 1;
            if self.work.nodes > budget {
                return Err(Error::at(key.file, 0, "safety policy work budget exceeded"));
            }
            let unit = package.unit(key.file);
            let removed = report.removed_function_owner(key);
            if !unit.configured.active[key.node.get() as usize] && !removed {
                continue;
            }
            if !removed {
                completion = completion_for(report, module, key, completion, producer)?;
            }
            if !removed && let Some(producer) = producer {
                let changes = producer.changes(package, key, tail)?;
                let deprecated_origin = changes.deprecated;
                if !changes.entries.is_empty() || deprecated_origin.is_some() {
                    let growth = crate::support::retained::Growth::vector::<Row>(
                        self.rows.len(),
                        self.rows.capacity(),
                        1,
                    );
                    producer.diagnostic_payload(key, 1 + growth.work, growth.bytes)?;
                    let mut policy = self.rows[row as usize].policy;
                    for change in changes.entries {
                        policy.apply(key, change, self.cap)?;
                    }
                    row = u32::try_from(self.rows.len()).map_err(|_| {
                        Error::at(key.file, 0, "lint policy row identity exceeds 32 bits")
                    })?;
                    if let Some(origin) = deprecated_origin {
                        policy.deprecated_origin = Some(origin);
                    }
                    self.rows.push(Row {
                        policy: policy.capped(self.cap),
                        completion,
                    });
                }
                tail = changes.tail;
            }
            self.unreachable_denials |=
                self.rows[row as usize].policy.unreachable_patterns != Level::Allow;
            nodes[key.file.0 as usize][key.node.get() as usize] = row;
            if removed {
                continue;
            }
            if let Some(child) = package.children.get(&(module, key)) {
                let child_module = &package.modules[child.0 as usize];
                work.push((
                    *child,
                    NodeKey {
                        file: child_module.file,
                        node: child_module.root,
                    },
                    row,
                    tail,
                    completion,
                ));
                self.work.edges += 1;
                continue;
            }
            children.clear();
            unit.configured.ast.push_children(key.node, &mut children);
            self.work.edges += children.len();
            work.extend(
                children
                    .iter()
                    .rev()
                    .map(|&node| (module, NodeKey { node, ..key }, row, tail, completion)),
            );
        }
        Ok(())
    }
    fn at(&self, key: NodeKey) -> &Policy {
        self.nodes.as_ref().map_or(
            if self.cap.suppresses_lints() {
                &Policy::CAPPED
            } else {
                &Policy::DEFAULT
            },
            |files| &self.rows[files[key.file.0 as usize][key.node.get() as usize] as usize].policy,
        )
    }
    pub(super) fn explicit_deprecation(&self, key: NodeKey) -> bool {
        self.at(key).deprecation_explicit
    }
    pub(super) fn deprecated_origin(&self, key: NodeKey) -> Option<Tail> {
        self.at(key).deprecated_origin
    }
    pub(super) fn completion(&self, key: NodeKey) -> Completion {
        self.nodes.as_ref().map_or(Completion::Whole, |files| {
            self.rows[files[key.file.0 as usize][key.node.get() as usize] as usize].completion
        })
    }
    pub(super) fn expectation(
        &self,
        key: NodeKey,
        lint: crate::resolve::lint_policy::Lint,
    ) -> Option<crate::resolve::lint_policy::ExpectationId> {
        self.at(key).expectation(lint)
    }
    pub(super) fn expectation_ids(
        &self,
        key: NodeKey,
    ) -> Result<&[Option<crate::resolve::lint_policy::ExpectationId>], Error> {
        let policy = if let Some(files) = &self.nodes {
            let row = files
                .get(key.file.0 as usize)
                .and_then(|nodes| nodes.get(key.node.get() as usize))
                .and_then(|row| self.rows.get(*row as usize))
                .ok_or_else(|| Error::at(key.file, 0, "lint completion lost its lexical policy"))?;
            &row.policy
        } else {
            &Policy::DEFAULT
        };
        Ok(policy.expectation_ids())
    }
    pub(super) fn deprecated(&self, key: NodeKey) -> Level {
        self.at(key).deprecated
    }
    pub(super) fn deprecated_in_future(&self, key: NodeKey) -> Level {
        self.at(key).deprecated_in_future
    }
    pub(super) fn unfulfilled(&self, key: NodeKey) -> Level {
        self.at(key).unfulfilled
    }
    pub(super) fn atomic_ordering(&self, key: NodeKey) -> Level {
        self.at(key).atomic_ordering
    }
    pub(super) fn overflowing_literals(&self, key: NodeKey) -> Level {
        self.at(key).overflowing_literals
    }
    pub(super) fn implicit_provenance_casts(&self, key: NodeKey) -> Level {
        self.at(key).implicit_provenance_casts
    }
    pub(super) fn ffi_unwind_calls(&self, key: NodeKey) -> Level {
        self.at(key).ffi_unwind_calls
    }
    pub(super) fn checks_unreachable_pub(&self) -> bool {
        !self.cap.suppresses_lints()
            && self
                .rows
                .iter()
                .any(|row| row.policy.unreachable_pub != Level::Allow)
    }
    pub(super) fn checks_missing_debug(&self) -> bool {
        !self.cap.suppresses_lints()
            && self
                .rows
                .iter()
                .any(|row| row.policy.missing_debug_implementations != Level::Allow)
    }
    pub(super) fn missing_debug_implementations(&self, key: NodeKey) -> Level {
        self.at(key).missing_debug_implementations
    }
    pub(super) fn checks_multiple_supertraits(&self) -> bool {
        !self.cap.suppresses_lints()
            && self
                .rows
                .iter()
                .any(|row| row.policy.multiple_supertrait_upcastable != Level::Allow)
    }
    pub(super) fn multiple_supertrait_upcastable(&self, key: NodeKey) -> Level {
        self.at(key).multiple_supertrait_upcastable
    }
    pub(super) fn checks_missing_docs(&self) -> bool {
        !self.cap.suppresses_lints()
            && self
                .rows
                .iter()
                .any(|row| row.policy.missing_docs != Level::Allow)
    }
    pub(super) fn missing_docs(&self, key: NodeKey) -> Level {
        self.at(key).missing_docs
    }
    pub(super) fn checks_legacy_pattern_lint(&self) -> bool {
        !self.cap.suppresses_lints()
            && self
                .rows
                .iter()
                .any(|row| row.policy.rust_2021_incompatible_or_patterns != Level::Allow)
    }
    pub(super) fn rust_2021_incompatible_or_patterns(&self, key: NodeKey) -> Level {
        self.at(key).rust_2021_incompatible_or_patterns
    }
    pub(super) fn anonymous_parameters(&self, key: NodeKey) -> Level {
        self.at(key).anonymous_parameters
    }
    pub(super) fn bare_trait_objects(&self, key: NodeKey) -> Level {
        self.at(key).bare_trait_objects
    }
    pub(super) fn ellipsis_inclusive_range_patterns(&self, key: NodeKey) -> Level {
        self.at(key).ellipsis_inclusive_range_patterns
    }
    pub(super) fn array_into_iter(&self, key: NodeKey) -> Level {
        self.at(key).array_into_iter
    }
    pub(super) fn unreachable_pub(&self, key: NodeKey) -> Level {
        self.at(key).unreachable_pub
    }
    pub(super) fn invalid_null_arguments(&self, key: NodeKey) -> Level {
        self.at(key).invalid_null_arguments
    }
    pub(super) fn invalid_reference_casting(&self, key: NodeKey) -> Level {
        self.at(key).invalid_reference_casting
    }
    pub(super) fn ptr_to_integer_transmute_in_consts(&self, key: NodeKey) -> Level {
        self.at(key).ptr_to_integer_transmute_in_consts
    }
    pub(super) fn hidden_glob_reexports(&self, key: NodeKey) -> Level {
        self.at(key).hidden_glob_reexports
    }
    pub(super) fn ineffective_unstable_trait_impl(&self, key: NodeKey) -> Level {
        self.at(key).ineffective_unstable_trait_impl
    }
    pub(super) fn unreachable_patterns(&self, key: NodeKey) -> Level {
        self.at(key).unreachable_patterns
    }
    pub(super) fn operation(&self, key: NodeKey) -> Level {
        self.at(key).operation
    }
    pub(super) fn old_unsafe_operation(&self, key: NodeKey) -> Level {
        let policy = self.at(key);
        if policy.operation_explicit {
            policy.operation
        } else {
            Level::Allow
        }
    }
    pub(super) fn deprecated_safe_2024(&self, key: NodeKey) -> Level {
        self.at(key).deprecated_safe_2024
    }
    pub(super) fn dangerous_autorefs(&self, key: NodeKey) -> Level {
        self.at(key).dangerous_autorefs
    }
    pub(super) fn reference(&self, key: NodeKey) -> Level {
        self.at(key).reference
    }
    pub(super) fn has_unreachable_denials(&self) -> bool {
        self.unreachable_denials
    }
    pub(super) fn must_use(&self, key: NodeKey) -> Level {
        self.at(key).must_use
    }
    pub(super) fn unused_attributes(&self, key: NodeKey) -> Level {
        self.at(key).unused_attributes
    }
    pub(super) fn invalid_doc_attributes(&self, key: NodeKey) -> Level {
        self.at(key).invalid_doc_attributes
    }
    pub(super) fn unused_visibilities(&self, key: NodeKey) -> Level {
        self.at(key).unused_visibilities
    }
    pub(super) fn duplicate_macro_attributes(&self, key: NodeKey) -> Level {
        self.at(key).duplicate_macro_attributes
    }
    pub(super) fn ambiguous_derive_helpers(&self, key: NodeKey) -> Level {
        self.at(key).ambiguous_derive_helpers
    }
    pub(super) fn diagnostic_attributes(&self, key: NodeKey, index: usize) -> Level {
        self.at(key).diagnostic_attributes[index]
    }
    pub(super) fn work(&self) -> Work {
        self.work
    }
}
impl crate::sema::model::Declarations {
    pub(crate) fn require_lint_context(&self, report: &Report) -> Result<(), Error> {
        self.safety_policies.require_context(report)
    }
}

#[cfg(test)]
impl crate::sema::model::Declarations {
    pub(crate) fn retained_policy_storage(&self) -> (usize, usize, usize) {
        self.safety_policies.retained_storage()
    }
    pub(crate) fn retained_policy_rows(&self) -> (usize, usize, usize) {
        let rows = &self.safety_policies.rows;
        (rows.len(), rows.capacity(), size_of::<Row>())
    }
}

fn root_file(report: &Report) -> crate::resolve::unit::FileId {
    report.package.modules[0].file
}

fn package_key_definition(
    report: &Report,
    module: ModuleId,
    owner: NodeKey,
    node: crate::syntax::ast::NodeId,
) -> Option<crate::resolve::model::DefId> {
    report
        .resolution
        .item_definitions
        .get(&(module, node, crate::resolve::model::Namespace::Value))
        .copied()
        .or_else(|| {
            report
                .resolution
                .item_definitions
                .get(&(module, owner.node, crate::resolve::model::Namespace::Value))
                .copied()
        })
}

fn completion_for(
    report: &Report,
    module: ModuleId,
    key: NodeKey,
    inherited: Completion,
    producer: Option<&Producer>,
) -> Result<Completion, Error> {
    use crate::syntax::{ast::Kind, item::ItemKind};
    let unit = report.package.unit(key.file);
    let mut node = key.node;
    while let Kind::Attributed { value, .. } = unit.configured.ast.node(node).kind {
        if let Some(producer) = producer {
            producer.attribute_read(key, 1)?;
        }
        node = value;
    }
    let Kind::Item(index) = unit.configured.ast.node(node).kind else {
        return Ok(inherited);
    };
    let identity = || {
        package_key_definition(report, module, key, node).ok_or_else(|| {
            Error::at(
                key.file,
                0,
                "lint completion lost actual declaration identity",
            )
        })
    };
    match unit.configured.ast.items[index as usize].kind {
        ItemKind::Function { body: Some(_), .. } => Ok(Completion::Function(identity()?)),
        ItemKind::Const { value: Some(_), .. } | ItemKind::Static { value: Some(_), .. } => {
            Ok(Completion::Initializer(identity()?))
        }
        ItemKind::Function { body: None, .. }
        | ItemKind::Const { value: None, .. }
        | ItemKind::Static { value: None, .. }
        | ItemKind::Use(_) => Ok(Completion::Declaration),
        _ => Ok(inherited),
    }
}
