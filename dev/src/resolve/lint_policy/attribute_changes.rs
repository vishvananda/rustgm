//! Parse retained lint trees once for one authenticated configured owner.
use super::{
    Change, Level, Lint, Violation,
    producer::{Parsed, Witness, Work},
};
use crate::{
    lex::token::Punctuation,
    resolve::{
        package::Package,
        unit::{NodeKey, Unit},
    },
    syntax::{
        attribute::{Attribute, Input},
        token_tree::{Forest, Tree, TreeRange},
    },
};
pub(super) fn owner(
    package: &Package,
    key: NodeKey,
    expectation_start: usize,
    effects: std::ops::Range<usize>,
    work: &mut Work,
    cap: crate::support::diagnostics::LintCap,
) -> Result<(Parsed, u32), Violation> {
    let unit = package.unit(key.file);
    let (rows, pairs) = counts(unit, key, effects.clone(), work)?;
    let bytes = rows
        .saturating_mul(size_of::<Witness>())
        .saturating_add(pairs.saturating_mul(size_of::<(u32, Tree)>()));
    work.charge(key, effects.len().saturating_add(pairs), bytes)?;
    let mut witnesses = Vec::with_capacity(rows);
    let mut trees = Vec::with_capacity(pairs);
    let mut parsed = Parsed::default();
    let mut deferred = 0_u32;
    for (effect, attribute, forest) in unit.retained_indexed_attributes(effects) {
        let covered = coverage(forest, attribute, unit.source.text(), key)?;
        let effect = u32::try_from(effect)
            .map_err(|_| invalid(key, attribute, "lint effect index exceeds 32 bits"))?;
        witnesses.push(Witness {
            effect,
            capture: unit.configured.effects[effect as usize].capture,
            attribute,
            tree_count: covered.count,
        });
        for range in covered.ranges {
            for index in range.start..range.end {
                trees.push((index, forest.nodes()[index as usize]));
            }
        }
        if attribute.name(forest, unit.source.text()) == Some("deprecated") {
            if parsed.deprecated.is_some() {
                return Err(invalid(key, attribute, "duplicate deprecated attribute"));
            }
            parsed.attributes += 1;
            work.attributes += 1;
            parsed.deprecated = Some(Box::new(deprecation(
                forest,
                attribute,
                unit.source.text(),
                key,
                work,
            )?));
        }
        if let Some(level) = covered.level {
            changes(
                &mut parsed,
                forest,
                attribute,
                Setting {
                    level,
                    expectation_start,
                    effect,
                    cap,
                    unit,
                    deferred: &mut deferred,
                },
                key,
                work,
            )?;
        }
    }
    // The pinned Global allocator reports exact requested capacity. Exact push
    // counts leave no shrink/copy allocation when these buffers become boxes.
    if witnesses.len() != rows
        || witnesses.capacity() != rows
        || trees.len() != pairs
        || trees.capacity() != pairs
    {
        return Err(super::producer::invalid(
            key,
            "lint witness allocation changed its exact extent",
        ));
    }
    if let Some(deprecated) = &parsed.deprecated {
        work.charge(key, 4, 0)?;
        deprecated.validate_staged(package, key)?;
    }
    parsed.witnesses = witnesses.into_boxed_slice();
    parsed.trees = trees.into_boxed_slice();
    Ok((parsed, deferred))
}
fn counts(
    unit: &Unit,
    key: NodeKey,
    effects: std::ops::Range<usize>,
    work: &mut Work,
) -> Result<(usize, usize), Violation> {
    work.charge(key, effects.len().saturating_mul(2), 0)?;
    if unit
        .configured
        .effects
        .get(effects.clone())
        .is_none_or(|values| {
            values
                .iter()
                .any(|effect| effect.capture as usize >= unit.configured.ast.attributes.len())
        })
    {
        return Err(super::producer::invalid(
            key,
            "lint source effects or captures are missing",
        ));
    }
    let (mut rows, mut pairs) = (0_usize, 0_usize);
    for (effect, attribute, forest) in unit.retained_indexed_attributes(effects) {
        u32::try_from(effect)
            .map_err(|_| invalid(key, attribute, "lint effect index exceeds 32 bits"))?;
        let covered = coverage(forest, attribute, unit.source.text(), key)?;
        rows = rows.saturating_add(1);
        pairs = pairs.saturating_add(covered.count as usize);
    }
    Ok((rows, pairs))
}
pub(super) struct Coverage {
    pub ranges: [TreeRange; 2],
    pub count: u32,
    level: Option<Level>,
}
pub(super) fn coverage(
    forest: &Forest,
    attribute: Attribute,
    source: &str,
    key: NodeKey,
) -> Result<Coverage, Violation> {
    if attribute.path.start > attribute.path.end
        || attribute.path.end as usize > forest.nodes().len()
    {
        return Err(invalid(
            key,
            attribute,
            "lint source path witness has an invalid retained range",
        ));
    }
    let name = if matches!(attribute.input, Input::Doc(_))
        || attribute.path.end - attribute.path.start == 1
    {
        attribute.name(forest, source)
    } else {
        None
    };
    let level = match name {
        Some("expect") => Some(Level::Expect),
        Some("allow") => Some(Level::Allow),
        Some("warn") => Some(Level::Warn),
        Some("deny") => Some(Level::Deny),
        Some("forbid") => Some(Level::Forbid),
        _ => None,
    };
    let input = if level.is_some()
        || matches!(
            name,
            Some("deprecated" | "unstable" | "unstable_feature_bound")
        ) {
        match attribute.input {
            Input::Delimited(group) => TreeRange {
                start: group,
                end: forest.after(group),
            },
            Input::Equals(range) => range,
            Input::Empty | Input::Doc(_) => TreeRange { start: 0, end: 0 },
        }
    } else {
        TreeRange { start: 0, end: 0 }
    };
    let ranges = [attribute.path, input];
    let mut count = 0_u32;
    for range in ranges {
        if range.start > range.end || range.end as usize > forest.nodes().len() {
            return Err(invalid(
                key,
                attribute,
                "lint source tree witness has an invalid retained range",
            ));
        }
        count = count
            .checked_add(range.end - range.start)
            .ok_or_else(|| invalid(key, attribute, "lint witness tree count exceeds 32 bits"))?;
    }
    Ok(Coverage {
        ranges,
        count,
        level,
    })
}
struct Setting<'a> {
    level: Level,
    expectation_start: usize,
    effect: u32,
    cap: crate::support::diagnostics::LintCap,
    unit: &'a Unit,
    deferred: &'a mut u32,
}
fn changes(
    parsed: &mut Parsed,
    forest: &Forest,
    attribute: Attribute,
    mut setting: Setting<'_>,
    key: NodeKey,
    work: &mut Work,
) -> Result<(), Violation> {
    let (level, effect) = (setting.level, setting.effect);
    let source = setting.unit.source.text();
    if setting.cap.suppresses_lints() && attribute.unsafe_wrapper {
        return Err(invalid(
            key,
            attribute,
            "capped lint attributes cannot use unsafe wrappers",
        ));
    }
    parsed.attributes += 1;
    work.attributes += 1;
    let Input::Delimited(group) = attribute.input else {
        return Err(invalid(
            key,
            attribute,
            "lint attribute requires a parenthesized lint list",
        ));
    };
    let range = forest
        .children(group)
        .ok_or_else(|| invalid(key, attribute, "invalid lint list"))?;
    let mut index = range.start;
    let mut ordinal = 0_u32;
    let first = parsed.expectations.len();
    let mut reason = None;
    while index < range.end {
        let start = index;
        while index < range.end && !forest.punctuation(index, Punctuation::Comma) {
            work.charge(key, 1, 0)?;
            index = forest.after(index);
            parsed.entries += 1;
            work.entries += 1;
        }
        if forest.name(source, start) == Some("reason") {
            if reason.is_some()
                || index != start + 3
                || !forest.punctuation(start + 1, Punctuation::Equal)
            {
                return Err(invalid(
                    key,
                    attribute,
                    "lint reason requires one string literal",
                ));
            }
            reason = Some(string(forest, source, start + 2, key, attribute, work)?);
            if index < range.end && index + 1 != range.end {
                return Err(invalid(
                    key,
                    attribute,
                    "lint reason must be the last argument",
                ));
            }
        } else {
            let selected = if index == start + 1 {
                lints(forest, source, start)
            } else {
                &[]
            };
            if selected.is_empty() {
                deferred_lint(forest, attribute, key, start..index, &mut setting, work)?;
            }
            let expectation = if level == Level::Expect && !selected.is_empty() {
                Some(register(
                    parsed,
                    attribute,
                    (setting.expectation_start, effect, ordinal),
                    selected,
                    key,
                    work,
                )?)
            } else {
                None
            };
            parsed.entries += selected.len().saturating_sub(1);
            work.entries += selected.len().saturating_sub(1);
            for &lint in selected {
                work.charge(key, 1, 4 * size_of::<Change>())?;
                parsed.changes.push(Change {
                    lint,
                    level,
                    offset: attribute.span.start,
                    expectation,
                });
            }
            ordinal = ordinal
                .checked_add(1)
                .ok_or_else(|| invalid(key, attribute, "lint list ordinal overflow"))?;
        }
        if index < range.end {
            index += 1;
        }
    }
    if let Some(reason) = reason {
        for row in &mut parsed.expectations[first..] {
            work.charge(key, 1 + reason.len(), reason.len())?;
            row.reason = Some(reason.clone());
        }
    }
    Ok(())
}
fn deferred_lint(
    forest: &Forest,
    attribute: Attribute,
    key: NodeKey,
    range: std::ops::Range<u32>,
    setting: &mut Setting<'_>,
    work: &mut Work,
) -> Result<(), Violation> {
    if setting.cap.suppresses_lints() {
        optional_path(forest, setting.unit, key, attribute, range, work)?;
        if setting.level == Level::Expect {
            work.charge(key, 1, 0)?;
            *setting.deferred = setting.deferred.checked_add(1).ok_or_else(|| {
                invalid(key, attribute, "deferred diagnostic count exceeds 32 bits")
            })?;
        }
    } else if setting.level == Level::Expect {
        return Err(invalid(
            key,
            attribute,
            "unsupported lint expectation requires an implemented lint producer",
        ));
    }
    Ok(())
}

fn optional_path(
    forest: &Forest,
    unit: &Unit,
    key: NodeKey,
    attribute: Attribute,
    range: std::ops::Range<u32>,
    work: &mut Work,
) -> Result<(), Violation> {
    work.charge(key, (range.end - range.start) as usize, 0)?;
    let identifier = |index| {
        forest
            .token(index)
            .zip(forest.name(unit.source.text(), index))
            .filter(|(token, name)| {
                crate::lex::keyword::identifier_in(token.kind, name, unit.edition())
            })
            .map(|(_, name)| name)
    };
    let Some(first) = identifier(range.start) else {
        return Err(invalid(
            key,
            attribute,
            "capped lint attribute requires an identifier path",
        ));
    };
    work.charge(key, first.len(), 0)?;
    if range.end == range.start + 1 {
        return Ok(());
    }
    if range.end != range.start + 3 || !forest.punctuation(range.start + 1, Punctuation::ColonColon)
    {
        return Err(invalid(
            key,
            attribute,
            "capped lint attribute has malformed path arguments",
        ));
    }
    let Some(last) = identifier(range.start + 2) else {
        return Err(invalid(
            key,
            attribute,
            "capped tool lint requires an identifier",
        ));
    };
    work.charge(key, last.len(), 0)?;
    // rustc's own lint tools are `clippy`, `rustc` and `rustdoc`; the other
    // predefined attribute tools are also accepted in lint paths.
    if !matches!(first, "rustc" | "rustdoc")
        && crate::support::decorations::PredefinedTool::named(first).is_none()
    {
        return Err(invalid(
            key,
            attribute,
            "unregistered tool in capped lint attribute",
        ));
    }
    Ok(())
}
fn register(
    parsed: &mut Parsed,
    attribute: Attribute,
    (start, effect, ordinal): (usize, u32, u32),
    selected: &[Lint],
    key: NodeKey,
    work: &mut Work,
) -> Result<super::ExpectationId, Violation> {
    let id = start
        .checked_add(parsed.expectations.len())
        .and_then(super::ExpectationId::from_index)
        .ok_or_else(|| invalid(key, attribute, "expectation identity exceeds 32 bits"))?;
    let growth = crate::support::retained::Growth::vector::<super::expectations::Expectation>(
        parsed.expectations.len(),
        parsed.expectations.capacity(),
        1,
    );
    work.charge(key, 1 + growth.work, growth.bytes)?;
    work.expectations = work.expectations.saturating_add(1);
    parsed.expectations.push(super::expectations::Expectation {
        effect,
        ordinal,
        span: attribute.span,
        lint: selected[0],
        members: selected
            .iter()
            .try_fold(0_u64, |mask, lint| lint.mask().map(|member| mask | member))
            .ok_or_else(|| invalid(key, attribute, "invalid lint expectation member"))?,
        reason: None,
        early: std::cell::Cell::new(false),
    });
    Ok(id)
}
fn string(
    forest: &Forest,
    source: &str,
    index: u32,
    key: NodeKey,
    attribute: Attribute,
    work: &mut Work,
) -> Result<Box<str>, Violation> {
    let token = forest
        .token(index)
        .ok_or_else(|| invalid(key, attribute, "attribute requires a string literal"))?;
    work.charge(
        key,
        1 + (token.end - token.start) as usize,
        2 * (token.end - token.start) as usize,
    )?;
    let Some(crate::literal::Value::String(bytes)) = crate::literal::interpret(source, token)
        .map_err(|_| invalid(key, attribute, "invalid attribute string literal"))?
    else {
        return Err(invalid(
            key,
            attribute,
            "attribute requires a string literal",
        ));
    };
    String::from_utf8(bytes.into_owned())
        .map(String::into_boxed_str)
        .map_err(|_| invalid(key, attribute, "attribute requires UTF-8 string data"))
}
fn deprecation(
    forest: &Forest,
    attribute: Attribute,
    source: &str,
    key: NodeKey,
    work: &mut Work,
) -> Result<super::expectations::Deprecation, Violation> {
    if attribute.unsafe_wrapper {
        return Err(invalid(
            key,
            attribute,
            "deprecated is not an unsafe attribute",
        ));
    }
    work.charge(key, 1, size_of::<super::expectations::Deprecation>())?;
    let mut result = super::expectations::Deprecation {
        span: attribute.span,
        note: None,
        since: None,
        suggestion: None,
        release: super::deprecated_since::Since::Unspecified,
    };
    if attribute.input == Input::Empty {
        return Ok(result);
    }
    // `#[deprecated = "note"]` gives only the note.
    if let Input::Equals(range) = attribute.input {
        if range.end != range.start + 1 {
            return Err(invalid(
                key,
                attribute,
                "attribute requires a string literal",
            ));
        }
        result.note = Some(string(forest, source, range.start, key, attribute, work)?);
        return Ok(result);
    }
    let Input::Delimited(group) = attribute.input else {
        return Err(invalid(
            key,
            attribute,
            "deprecated requires named string arguments",
        ));
    };
    let range = forest
        .children(group)
        .ok_or_else(|| invalid(key, attribute, "invalid deprecated arguments"))?;
    let mut index = range.start;
    while index < range.end {
        work.charge(key, 1, 0)?;
        let name = forest.name(source, index);
        let occupied = match name {
            Some("note") => result.note.is_some(),
            Some("since") => result.since.is_some(),
            Some("suggestion") => result.suggestion.is_some(),
            _ => return Err(invalid(key, attribute, "unsupported deprecated argument")),
        };
        if occupied || index + 2 >= range.end || !forest.punctuation(index + 1, Punctuation::Equal)
        {
            return Err(invalid(
                key,
                attribute,
                "deprecated requires unique named string arguments",
            ));
        }
        let value = string(forest, source, index + 2, key, attribute, work)?;
        match name {
            Some("note") => result.note = Some(value),
            Some("since") => result.since = Some(value),
            _ => {
                let span = crate::syntax::token_tree::Span {
                    start: forest
                        .tree(index)
                        .ok_or_else(|| invalid(key, attribute, "missing suggestion name"))?
                        .span
                        .start,
                    end: forest
                        .tree(index + 2)
                        .ok_or_else(|| invalid(key, attribute, "missing suggestion value"))?
                        .span
                        .end,
                };
                result.suggestion = Some((value, span));
            }
        }
        index += 3;
        if index < range.end {
            if !forest.punctuation(index, Punctuation::Comma) {
                return Err(invalid(
                    key,
                    attribute,
                    "deprecated arguments require commas",
                ));
            }
            index += 1;
        }
    }
    work.charge(
        key,
        result
            .since
            .as_deref()
            .map_or(0, |text| text.len().saturating_mul(2))
            .saturating_add(1),
        0,
    )?;
    result.release = super::deprecated_since::Since::parse(result.since.as_deref());
    Ok(result)
}
fn invalid(key: NodeKey, attribute: Attribute, message: &'static str) -> Violation {
    Violation {
        key,
        offset: attribute.span.start,
        message,
    }
}
fn lints(forest: &Forest, source: &str, index: u32) -> &'static [Lint] {
    match forest.name(source, index) {
        Some("deprecated") => &[Lint::Deprecated],
        Some("deprecated_in_future") => &[Lint::DeprecatedInFuture],
        Some("missing_debug_implementations") => &[Lint::MissingDebugImplementations],
        Some("multiple_supertrait_upcastable") => &[Lint::MultipleSupertraitUpcastable],
        Some("missing_docs") => &[Lint::MissingDocs],
        Some("rust_2021_incompatible_or_patterns") => &[Lint::Rust2021IncompatibleOrPatterns],
        Some("anonymous_parameters" | "rust_2018_compatibility") => &[Lint::AnonymousParameters],
        Some("bare_trait_objects") => &[Lint::BareTraitObjects],
        Some("ellipsis_inclusive_range_patterns") => &[Lint::EllipsisInclusiveRangePatterns],
        Some("array_into_iter") => &[Lint::ArrayIntoIter],
        Some("rust_2021_compatibility") => &[
            Lint::ArrayIntoIter,
            Lint::BareTraitObjects,
            Lint::EllipsisInclusiveRangePatterns,
            Lint::Rust2021IncompatibleOrPatterns,
        ],
        Some("ffi_unwind_calls") => &[Lint::FfiUnwindCalls],
        Some("hidden_glob_reexports") => &[Lint::HiddenGlobReexports],
        Some("ineffective_unstable_trait_impl") => &[Lint::IneffectiveUnstableTraitImpl],
        Some("unfulfilled_lint_expectations") => &[Lint::UnfulfilledExpectations],
        Some("unsafe_op_in_unsafe_fn") => &[Lint::Operation],
        Some("deprecated_safe_2024" | "deprecated_safe") => &[Lint::DeprecatedSafe2024],
        Some("static_mut_refs") => &[Lint::Reference],
        Some("dangerous_implicit_autorefs") => &[Lint::DangerousImplicitAutorefs],
        Some("invalid_atomic_ordering") => &[Lint::AtomicOrdering],
        Some("unreachable_patterns") => &[Lint::UnreachablePatterns],
        Some("unused_must_use") => &[Lint::MustUse],
        Some("unused_attributes") => &[Lint::UnusedAttributes],
        Some("invalid_doc_attributes") => &[Lint::InvalidDocAttributes],
        Some("overflowing_literals") => &[Lint::OverflowingLiterals],
        Some("implicit_provenance_casts") => &[Lint::ImplicitProvenanceCasts],
        Some("unreachable_pub") => &[Lint::UnreachablePub],
        Some("ptr_to_integer_transmute_in_consts") => &[Lint::PtrToIntegerTransmuteInConsts],
        Some("invalid_null_arguments") => &[Lint::InvalidNullArguments],
        Some("invalid_reference_casting") => &[Lint::InvalidReferenceCasting],
        Some("unused_visibilities") => &[Lint::UnusedVisibilities],
        Some("duplicate_macro_attributes") => &[Lint::DuplicateMacroAttributes],
        Some("ambiguous_derive_helpers" | "future_incompatible") => &[Lint::AmbiguousDeriveHelpers],
        Some("malformed_diagnostic_attributes") => &[Lint::DiagnosticAttributes(0)],
        Some("malformed_diagnostic_format_literals") => &[Lint::DiagnosticAttributes(1)],
        Some("misplaced_diagnostic_attributes") => &[Lint::DiagnosticAttributes(2)],
        Some("unknown_or_malformed_diagnostic_attributes") => &[
            Lint::DiagnosticAttributes(0),
            Lint::DiagnosticAttributes(1),
            Lint::DiagnosticAttributes(2),
        ],
        _ => &[],
    }
}
