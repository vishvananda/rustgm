#!/usr/bin/env python3
"""Audit assignment fixtures against their inspection mode and feature owners."""

import argparse
from collections import Counter, defaultdict
from dataclasses import asdict, dataclass
from functools import cache
from hashlib import sha256
import json
from pathlib import Path, PurePosixPath
import re
import subprocess
import sys

from assignment_plan import fixture_owners, validate as load_plan
from case_inputs import support_files
from course import ROOT, SIDECARS, check_relative_path
from course_suites import check_publishers
from grade_consumers import load_groups
from reference_batches import case_digest
from rust_audit import PARSER


@dataclass(frozen=True)
class Rule:
    feature: str
    owner: int
    modes: frozenset[str]


LOWIR = frozenset({"--emit-lowir"})
# These are prerequisites of the build itself. A consumer that never refers
# to std by name still needs PA36 when the grader compiles the std graph.
CONSUMER_OWNERS = {
    "standalone-core": 32,
    "whole-graph-alloc": 33,
    "whole-graph-core-crates": 35,
    "whole-graph-alloc-crates": 35,
    "whole-graph-unicode": 35,
    "whole-graph-std": 36,
}
TYPED = LOWIR | {"--emit-types", "--emit-body-ir", "--emit-layouts", "--emit-patterns",
                 "--emit-ownership", "--emit-regions", "--emit-loans", "--emit-semantics",
                 "--emit-trait-semantics", "--emit-generic-semantics", "--emit-constants"}
ASYNC = Rule("async lowering", 43, LOWIR)
CALLABLE_TRAIT = Rule("callable trait bounds", 24, TYPED)
INDEX_IMPL = Rule("overloaded indexing", 26, TYPED)
CALLABLE_TRAIT_NAMES = {b"Fn", b"FnMut", b"FnOnce"}
SOURCE_RULES = {
    "macro_definition": Rule("macro matching and expansion", 7,
                             TYPED | {"--emit-expanded", "--emit-expanded-crate"}),
    "closure_expression": Rule("closure lowering", 24, LOWIR),
    "abstract_type": Rule("impl Trait", 21, TYPED),
    "union_item": Rule("union semantics", 27, TYPED),
    "try_expression": Rule("Try protocol", 26, LOWIR),
    "variadic_parameter": Rule("C variadics", 30, TYPED),
    "async_block": ASYNC,
    "await_expression": ASYNC,
}
ORACLE_RULES = (
    (re.compile(rb"^    (?:%\w+ = )?(atomic_(?:load|store|exchange|add_fetch|compare_exchange|fence))\b"),
     Rule("atomic operations", 28, LOWIR)),
    (re.compile(rb"^    (?:%\w+ = )?(va_(?:start|arg|copy|end))\b"),
     Rule("C variadics", 30, LOWIR)),
)
ASM_HEADER = re.compile(rb"^assembly @asm\d+ (?:intel|att)\b")
ASM_PIECE = re.compile(rb"^  (?:text |use )")
INLINE_ASM_RULE = Rule("inline assembly", 42, LOWIR)
FEATURE_OWNER = re.compile(r"pa([1-9][0-9]*)\..+")
PA_PATH = re.compile(r"pa[1-9][0-9]*")
SOURCE_MODES = frozenset().union(*(rule.modes for rule in SOURCE_RULES.values()))
REVIEW_PATH = Path("docs/assignment-placement-reviews.json")


@dataclass(frozen=True, order=True)
class Evidence:
    owner: int
    feature: str
    kind: str
    path: str
    line: int | None = None


@dataclass(frozen=True)
class Case:
    manifest: str
    mode: str
    entry: dict


def fixture_inventory(root):
    """Use the worktree's Git inventory so ignored run output never enters the scan."""
    result = subprocess.run(
        ["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard",
         "--", ":(glob)pa*/tests/**"],
        cwd=root, check=True, stdout=subprocess.PIPE,
    )
    paths = {PurePosixPath(path) for path in result.stdout.decode().split("\0") if path}
    return {path for path in paths if PA_PATH.fullmatch(path.parts[0]) and (root / path).is_file()}


def load_cases(root, stages, units, pas):
    manifests = [(stage["path"], f"{stage['path']}/tests/manifest.json") for stage in stages
                 if stage["path"] in pas and stage["status"] != "planned"
                 and stage.get("suite_kind", "text") == "text"]
    manifests += [(unit["owner"], unit["manifest"]) for unit in units
                  if unit["owner"] in pas and "manifest" in unit]
    cases = {}
    for pa, manifest in manifests:
        data = json.loads((root / manifest).read_bytes())
        seen = set()
        for entry in data["cases"]:
            primary = input_path(pa, entry["path"])
            if primary in seen:
                raise ValueError(f"{manifest}: duplicate primary: {primary}")
            seen.add(primary)
            cases[primary] = Case(manifest, entry.get("mode", data["mode"]), entry)
    for stage in stages:
        pa = stage["path"]
        if pa not in pas or stage["status"] == "planned" or stage.get("suite_kind") != "consumers":
            continue
        _, groups, _ = load_groups(root, pa)
        for group, outcomes in groups:
            manifest = input_path(pa, group["outcomes"]).as_posix()
            strategy = group["strategy"]
            if strategy not in CONSUMER_OWNERS:
                raise ValueError(f"{manifest}: unknown consumer strategy: {strategy}")
            for row in outcomes["cases"]:
                primary = input_path(pa, row["path"])
                if primary in cases:
                    raise ValueError(f"{manifest}: duplicate primary: {primary}")
                # Consumer features are prose and status describes execution.
                # Keep the full row in the review digest, separate from the
                # feature IDs and compiler status used by the text grader.
                entry = {"path": row["path"], "input": "file", "consumer": row,
                         "consumer_strategy": strategy, "exit_status": int("compile_rejection" in row)}
                cases[primary] = Case(manifest, stage["mode"], entry)
    return cases


def input_path(pa, name):
    check_relative_path(name, pa)
    path = PurePosixPath(pa) / name
    if not path.is_relative_to(PurePosixPath(pa) / "tests"):
        raise ValueError(f"{pa}: fixture input outside tests: {name}")
    return path


def read_input(root, path):
    file = root / path
    tests = root / path.parts[0] / "tests"
    if not file.resolve().is_relative_to(tests.resolve()):
        raise ValueError(f"fixture input escapes its assignment: {path}")
    return file.read_bytes()


def syntax_nodes(root):
    pending = [root]
    while pending:
        node = pending.pop()
        if node.type not in {"ERROR", "token_tree", "token_tree_pattern"}:
            yield node
            pending.extend(reversed(node.named_children))


def enclosing(node, kinds):
    parent = node.parent
    while parent is not None and parent.type not in kinds:
        parent = parent.parent
    return parent


def name_of(node, field="name"):
    child = node.child_by_field_name(field)
    return child.text if child else None


def checked_demands(sources, mode, oracle):
    """Review successful typed uses across one case, including its declared companions.

    A spelling alone cannot prove what resolved. Only promote a foreign declaration
    when the emitted unit contains the corresponding definition or direct call.
    """
    functions, types, constants, primitive_aliases = set(), set(), set(), set()
    uses, foreign = {}, {}
    raw = False
    for path, data in sources:
        # The pinned grammar parses edition 2024 unsafe extern blocks as errors.
        # Removing the modifier here preserves lines and keeps token trees opaque.
        tree = PARSER.parse(re.sub(rb'\bunsafe(?=\s+extern\s*"C"\s*\{)', b'      ', data))
        for node in syntax_nodes(tree.root_node):
            if node.has_error:
                continue
            kind, line = node.type, node.start_point.row + 1
            if kind in {"struct_item", "enum_item", "type_item", "trait_item", "type_parameter"}:
                types.add(name_of(node))
                target = node.child_by_field_name("type")
                if kind == "type_item" and target and target.type == "primitive_type":
                    primitive_aliases.add(name_of(node))
            if kind in {"function_item", "function_signature_item"}:
                name = name_of(node)
                functions.add(name)
                modifiers = next((n for n in node.named_children if n.type == "function_modifiers"), None)
                if modifiers and any(n.type == "const" for n in modifiers.children):
                    constants.add(name)
                block = enclosing(node, {"foreign_mod_item"}) if kind == "function_signature_item" else modifiers
                if block and any(n.type == "extern_modifier" and re.fullmatch(rb'extern\s*"C"', n.text)
                                 for n in block.named_children):
                    foreign[name] = kind == "function_item"
                continue
            feature = None
            if kind == "match_expression":
                feature = (13, "match expressions", None)
            elif kind == "associated_type" and enclosing(node, {"trait_item"}):
                feature = (20, "associated type declarations", None)
            elif kind == "const_block":
                feature = (25, "inline const evaluation", None)
            elif kind == "call_expression":
                callee = node.child_by_field_name("function")
                if callee and callee.type == "field_expression" and name_of(callee, "field") == b"len":
                    feature = (26, "slice length", b"len")
                elif callee and enclosing(node, {"const_item", "static_item"}):
                    if callee.type == "generic_function":
                        callee = callee.child_by_field_name("function")
                    if callee and callee.type in {"identifier", "scoped_identifier"}:
                        feature = (25, "constant initializer call", name_of(callee) or callee.text)
            elif kind == "type_identifier" and node.text in {b"Option", b"Result"}:
                # A qualified name such as fmt::Result does not use the prelude.
                if node.parent.type != "scoped_type_identifier":
                    feature = (26, "prelude " + node.text.decode(), node.text)
            elif kind == "scoped_identifier" and name_of(node) in {b"MAX", b"MIN"}:
                prefix = node.child_by_field_name("path")
                if prefix and prefix.type == "primitive_type":
                    feature = (26, "primitive associated constants", None)
                elif prefix and name_of(prefix, "path") == b"Self":
                    feature = (26, "primitive associated constants", name_of(prefix))
            elif kind == "pointer_type" or (kind == "reference_expression" and
                                            any(c.type == "raw" for c in node.children)):
                raw = True
            elif kind == "unary_expression" and node.text.startswith(b"*") and enclosing(
                    node, {"unsafe_block"}):
                feature = (27, "unsafe pointer access", None)
            elif kind == "static_item" and any(c.type == "mutable_specifier" for c in node.children):
                feature = (27, "mutable static", None)
            if feature:
                uses.setdefault(feature, (path, line))

    for (owner, feature, name), (path, line) in uses.items():
        if ((name == b"len" and name in functions)
                or (feature.startswith("prelude ") and name in types)
                or (feature == "constant initializer call" and name not in constants)
                or (feature == "primitive associated constants" and name and name not in primitive_aliases)
                or (feature == "unsafe pointer access" and not raw)):
            continue
        yield Evidence(owner, feature, "source", path, line)
    if mode not in LOWIR or not foreign or not oracle:
        return
    path, output = oracle
    declared = set(re.findall(rb"^declare function @([\w]+)\(", output, re.M))
    for line, text in enumerate(output.splitlines(), 1):
        definition = re.match(rb"^function @(\w+)\(", text)
        call = re.search(rb"\bcall [^@]*@(\w+)\(", text)
        if definition and foreign.get(definition[1]):
            yield Evidence(30, "C export", "oracle", path, line)
        if call and call[1] in declared and foreign.get(call[1]) is False:
            yield Evidence(30, "C call", "oracle", path, line)


def source_markers(data, *, edition=None):
    """Use syntax nodes so comments, literals and unexpanded macro tokens cannot match."""
    found = {}
    for node in syntax_nodes(PARSER.parse(data).root_node):
        # The grammar reads a field named .await as an await expression
        # even in the 2015 edition, where await is an ordinary identifier.
        if edition == "2015" and node.type == "await_expression":
            continue
        rule = SOURCE_RULES.get(node.type)
        if node.type == "function_modifiers" and any(child.type == "async" for child in node.children):
            rule = ASYNC
        elif node.type == "impl_item":
            # LowIR calls use opaque @rg.N identities. A pointer result cannot
            # establish which trait was selected. Flag the impl for review,
            # including providers and rejected cases, without inferring from [].
            trait = node.child_by_field_name("trait")
            if trait is not None and trait.type == "generic_type":
                trait = trait.child_by_field_name("type")
            if trait is not None and re.fullmatch(
                    rb"(?:::)?(?:core|std)::ops::Index(?:Mut)?", b"".join(trait.text.split())):
                rule = INDEX_IMPL
        elif node.type == "function_type":
            # A function pointer has no trait field, even with a for<'a> binder.
            trait = node.child_by_field_name("trait")
            if trait is not None:
                name = trait.child_by_field_name("name") or trait
                if name.text in CALLABLE_TRAIT_NAMES:
                    rule = CALLABLE_TRAIT
        if rule is not None and not node.has_error:
            found.setdefault(rule, node.start_point.row + 1)
    return found


def oracle_markers(data, path):
    found = {}
    asm_line = None
    for line, text in enumerate(data.splitlines(), 1):
        for pattern, rule in ORACLE_RULES:
            if pattern.match(text):
                found.setdefault(rule, Evidence(rule.owner, rule.feature, "oracle", path, line))
        if ASM_HEADER.match(text):
            asm_line = line
        elif asm_line is not None:
            if ASM_PIECE.match(text):
                found.setdefault(INLINE_ASM_RULE,
                                 Evidence(INLINE_ASM_RULE.owner, INLINE_ASM_RULE.feature,
                                          "oracle", path, asm_line))
                asm_line = None
            elif text == b"}":
                asm_line = None
    return list(found.values())


def declared_evidence(case, mode_owner, numbers):
    evidence = [Evidence(mode_owner, case.mode, "mode", case.manifest)]
    if strategy := case.entry.get("consumer_strategy"):
        evidence.append(Evidence(CONSUMER_OWNERS[strategy], strategy, "manifest", case.manifest))
    for feature in case.entry.get("features", []):
        owner = FEATURE_OWNER.fullmatch(feature)
        if owner is None or int(owner[1]) not in numbers:
            raise ValueError(f"{case.manifest}: unknown assignment feature: {feature}")
        evidence.append(Evidence(int(owner[1]), feature, "manifest", case.manifest))
    if case.entry.get("crates"):
        evidence.append(Evidence(29, "separate crate inputs", "manifest", case.manifest))
    if case.entry.get("native", {}).get("providers"):
        evidence.append(Evidence(30, "native C providers", "manifest", case.manifest))
    return evidence


def load_reviews(root):
    path = root / REVIEW_PATH
    if not path.exists():
        return {}
    data = json.loads(path.read_bytes())
    if data["schema"] != 1:
        raise ValueError(f"{REVIEW_PATH}: unknown review schema")
    reviews = {}
    for entry in data["reviews"]:
        case = entry.get("case")
        key = (case, entry["path"], entry["feature"])
        required = {"case", "case_sha256"} if case else {"contract", "contract_sha256"}
        if (key in reviews or not entry["reason"].strip()
                or set(entry) != {"path", "feature", "input_sha256", "reason"} | required):
            raise ValueError(f"{REVIEW_PATH}: invalid or duplicate review: {key}")
        check_relative_path(case or entry["contract"], REVIEW_PATH)
        check_relative_path(entry["path"], REVIEW_PATH)
        for field in ("input_sha256", "case_sha256" if case else "contract_sha256"):
            if not re.fullmatch(r"[a-f0-9]{64}", entry[field]):
                raise ValueError(f"{REVIEW_PATH}: invalid {field}: {key}")
        reviews[key] = entry
    return reviews


def review_reason(root, reviews, item, *, case_path=None, case=None):
    if item.kind != "source":
        return None
    decision = reviews.get((case_path, item.path, item.feature))
    if decision is None or sha256(read_input(root, PurePosixPath(item.path))).hexdigest() != decision["input_sha256"]:
        return None
    if case is not None:
        if case_digest(case.entry, case.mode) != decision["case_sha256"]:
            return None
    else:
        contract = (root / decision["contract"]).resolve()
        if (not contract.is_relative_to(root) or not contract.is_file()
                or sha256(contract.read_bytes()).hexdigest() != decision["contract_sha256"]):
            return None
    return decision["reason"]


def case_row(root, path, case, inputs, evidence, admitted, explicit_units, reviews):
    current = int(path.parts[0][2:])
    early, reviewed = [], []
    for item in sorted(set(evidence)):
        if item.owner in admitted:
            continue
        reason = review_reason(root, reviews, item, case_path=path.as_posix(), case=case)
        if reason is None:
            early.append(item)
        else:
            reviewed.append({**asdict(item), "reason": reason})
    observed = [item for item in evidence if item.kind != "source"]
    strongest = max(item.owner for item in observed)
    suggestion = max(item.owner for item in evidence)
    if any(item.kind != "source" for item in early):
        status = "early"
    elif early:
        status = "review"
    elif reviewed:
        status = "reviewed"
    elif (not explicit_units and suggestion < current
          and any(item.kind in {"manifest", "oracle"} for item in evidence)):
        status = "move-candidate"
    else:
        status = "ok"
    return {
        "path": path.as_posix(), "manifest": case.manifest, "mode": case.mode,
        "exit_status": case.entry["exit_status"],
        "status": status, "inputs": sorted(item.as_posix() for item in inputs),
        "evidence_floor": f"pa{strongest}",
        "suggested_pa": f"pa{suggestion}" if status == "move-candidate" else None,
        "evidence": [asdict(item) for item in sorted(set(evidence))],
        "early_evidence": [asdict(item) for item in early],
        **({"reviewed_evidence": reviewed} if reviewed else {}),
    }


def duplicates(root, cases, inventory):
    """Find byte-equal standalone stdin cases with identical observed contracts."""
    by_input = defaultdict(list)
    for path, case in cases.items():
        if case.entry.get("input", "stdin") != "stdin" or support_files(case.entry):
            continue
        settings = {key: value for key, value in case.entry.items()
                    if key not in {"path", "mode", "input", "features", "work_units",
                                   "source_sha256", "maintainer_origin"}}
        settings = json.dumps(settings, sort_keys=True, separators=(",", ":"))
        source = sha256(read_input(root, path)).digest()
        by_input[case.mode, settings, source].append(path)
    findings = []
    for (mode, _, _), paths in by_input.items():
        if len({path.parts[0] for path in paths}) < 2:
            continue
        by_oracles = defaultdict(list)
        for path in paths:
            oracles = [PurePosixPath(f"{path}{suffix}") for suffix in SIDECARS]
            if all(oracle in inventory for oracle in oracles):
                observed = tuple(sha256(read_input(root, oracle)).digest() for oracle in oracles)
                by_oracles[observed].append(path)
        for matching in by_oracles.values():
            if len({path.parts[0] for path in matching}) > 1:
                findings.append({"mode": mode, "paths": sorted(path.as_posix() for path in matching)})
    return sorted(findings, key=lambda group: group["paths"])


def audit(root, stages, units, requirements, inventory, pas):
    numbers = {stage["number"] for stage in stages}
    definitions = {stage["path"]: stage for stage in stages}
    foundational = {stage["number"] for stage in stages
                    if stage["number"] <= 24 and stage["status"] != "planned"}
    mode_owners = {}
    for stage in sorted(stages, key=lambda stage: stage["number"]):
        for mode in [stage["mode"], *stage.get("additional_modes", [])]:
            mode_owners.setdefault(mode, stage["number"])
    cases = load_cases(root, stages, units.values(), pas)
    reviews = load_reviews(root)
    claimed = set()
    results = []

    @cache
    def source(path, edition=None):
        return source_markers(read_input(root, path), edition=edition)

    for path, case in sorted(cases.items()):
        pa = path.parts[0]
        stage = definitions[pa]
        inputs = {path, *(input_path(pa, name) for name in support_files(case.entry))}
        if missing := inputs - inventory:
            raise ValueError(f"{case.manifest}: missing auditable inputs for {path}: {sorted(missing)}")
        claimed.update(inputs)
        if case.mode not in mode_owners:
            raise ValueError(f"{case.manifest}: unknown inspection mode: {case.mode}")
        owners = fixture_owners(stage, case.entry, units, requirements)
        admitted = (set(range(1, stage["number"] + 1)) if owners is None
                    else {int(owner[2:]) for owner in owners} | foundational)
        evidence = declared_evidence(case, mode_owners[case.mode], numbers)
        if case.mode in SOURCE_MODES:
            for item in sorted(inputs):
                if item.suffix == ".rs":
                    # A provider can use another edition than its consumer.
                    edition = case.entry.get("edition") if item == path else None
                    evidence.extend(Evidence(rule.owner, rule.feature, "source", item.as_posix(), line)
                                    for rule, line in source(item, edition).items()
                                    if case.mode in rule.modes)
        emitted = None
        if case.entry["exit_status"] == 0 and case.mode in LOWIR:
            oracle = PurePosixPath(f"{path}.ref")
            if oracle in inventory:
                emitted = (oracle.as_posix(), read_input(root, oracle))
                evidence.extend(oracle_markers(emitted[1], emitted[0]))
        if case.entry["exit_status"] == 0 and case.mode in TYPED and stage["number"] < 30:
            sources = ((item.as_posix(), read_input(root, item)) for item in sorted(inputs)
                       if item.suffix == ".rs")
            evidence.extend(checked_demands(sources, case.mode, emitted))
        results.append(case_row(root, path, case, inputs, evidence, admitted, owners is not None, reviews))

    source_only = sorted(path for path in inventory - claimed
                         if path.parts[0] in pas and path.suffix in {".rs", ".c", ".lowir"})
    draft_review = []
    for path in source_only:
        current = int(path.parts[0][2:])
        if path.suffix == ".rs":
            draft_review.extend(Evidence(rule.owner, rule.feature, "source", path.as_posix(), line)
                                for rule, line in source(path).items() if rule.owner > current)
        if path.suffix == ".lowir":
            uses = oracle_markers(read_input(root, path), path.as_posix())
            draft_review.extend(item for item in uses if item.owner > current)
    open_draft, reviewed_draft = [], []
    for item in sorted(draft_review):
        if reason := review_reason(root, reviews, item):
            reviewed_draft.append({**asdict(item), "reason": reason})
        else:
            open_draft.append(asdict(item))
    return {
        "summary": dict(Counter(row["status"] for row in results)),
        "cases": results,
        "outside_course_manifests": [path.as_posix() for path in source_only],
        "outside_course_manifest_review": open_draft,
        "outside_course_manifest_reviewed": reviewed_draft,
        "duplicate_contracts": duplicates(root, cases, inventory),
    }


def print_summary(report):
    counts = report["summary"]
    print(f"Placement audit: {len(report['cases'])} cases, {counts.get('early', 0)} early, "
          f"{counts.get('review', 0)} source findings to review, "
          f"{counts.get('move-candidate', 0)} possible earlier placements, "
          f"{counts.get('reviewed', 0)} reviewed")
    print(f"Inputs outside course manifests: {len(report['outside_course_manifests'])}")
    print(f"Feature observations in those inputs to review: {len(report['outside_course_manifest_review'])}")
    print(f"Reviewed observations in those inputs: {len(report['outside_course_manifest_reviewed'])}")
    print(f"Cross-assignment groups with matching inputs and oracles: {len(report['duplicate_contracts'])}")
    for row in report["cases"]:
        if row["status"] == "early":
            for item in row["early_evidence"]:
                if item["kind"] != "source":
                    where = f":{item['line']}" if item["line"] is not None else ""
                    print(f"{row['path']}: requires pa{item['owner']} "
                          f"({item['feature']}, {item['path']}{where})")
        elif row["status"] == "review":
            *remaining, latest = row["early_evidence"]
            more = f" and {len(remaining)} more" if remaining else ""
            outcome = " (expected rejection)" if row["exit_status"] != 0 else ""
            print(f"{row['path']}{outcome}: review pa{latest['owner']} {latest['feature']} "
                  f"in {latest['path']}:{latest['line']}{more}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=ROOT)
    parser.add_argument("--pa", action="append", help="limit the audit to the selected assignment")
    parser.add_argument("--json-out", type=Path, help="write the full inventory and evidence")
    parser.add_argument("--fail-on-early", action="store_true",
                        help="fail on early placement backed by manifest or committed oracle evidence")
    args = parser.parse_args()
    root = args.root.resolve()
    try:
        stages = json.loads((root / "assignments.json").read_bytes())["stages"]
        available = {stage["path"] for stage in stages}
        pas = set(args.pa) if args.pa else available
        if unknown := pas - available:
            raise ValueError(f"unknown assignments: {', '.join(sorted(unknown))}")
        ordered, requirements = load_plan(root, stages)
        check_publishers(root)
        report = audit(root, stages, {unit["id"]: unit for unit in ordered}, requirements,
                       fixture_inventory(root), pas)
        print_summary(report)
        if args.json_out:
            args.json_out.parent.mkdir(parents=True, exist_ok=True)
            args.json_out.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
        return int(args.fail_on_early and bool(report["summary"].get("early")))
    except (KeyError, OSError, ValueError, subprocess.CalledProcessError) as error:
        print(f"placement audit: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
