#!/usr/bin/env python3
"""Rust syntax-aware companion to cppgm_file_audit.pl (tree-sitter 0.25)."""
import argparse
from collections import defaultdict
from contextlib import redirect_stdout
import hashlib
from importlib.metadata import version
import io
import json
from pathlib import Path
import re
import sys

from tree_sitter import Language, Parser
import tree_sitter_rust

PARSER = Parser(Language(tree_sitter_rust.language()))
FUNCTIONS = {"function_item", "closure_expression", "macro_definition"}
COMMENTS = {"line_comment", "block_comment"}
PHASES = {"lex", "literal", "preprocess", "expand", "resolve", "syntax", "types", "sema", "body", "borrow", "const_eval", "abi", "lower", "lowir", "opt", "native", "support", "pipeline"}
ALLOWED_DEPENDENCIES = {
    "support": set(), "types": {"support", "lex"},
    "literal": {"support", "lex"},
    "expand": {"support", "lex", "literal", "syntax"},
    "resolve": {"support", "lex", "literal", "syntax", "expand"},
    "body": {"support", "types", "sema", "syntax", "resolve", "lex"},
    "borrow": {"support", "types", "body"},
    # Constant execution consumes shared typed values, operators and source identities.
    # Semantic analysis remains independent of CFG construction and execution.
    "const_eval": {"support", "types", "body", "sema", "resolve", "lex", "syntax"},
    "lex": {"support", "types"}, "preprocess": {"support", "lex", "types"},
    "syntax": {"support", "lex", "literal", "types", "preprocess"},
    "sema": {"support", "lex", "literal", "types", "syntax", "resolve", "abi"},
    "abi": {"support", "lex", "types"}, "lowir": {"support", "types"},
    "lower": {"support", "lex", "literal", "types", "syntax", "resolve", "sema", "body", "borrow", "const_eval", "abi", "lowir", "pipeline"},
    "pipeline": {"support", "types", "resolve", "sema", "body", "borrow", "const_eval"},
    "opt": {"support", "types", "lowir"},
    "native": {"support", "types", "abi", "lowir"},
}


# Use the same dependency rules for the original phase names and the Sol
# modules. In particular names/types/body checks expressions, while the
# control-flow graph is built in names/types/ir.
MODULE_PHASE = {
    "on_demand": "support", "arena_index": "support", "edition": "support", "fasthash": "support",
    "interner": "support", "source": "support", "identifier": "lex", "lexer": "lex",
    # cfg parses attributes from token trees after literal decoding.
    "assembly": "support", "numeric": "support", "operator": "support",
    "cfg": "syntax", "attribute": "syntax", "token_tree": "syntax", "parser": "syntax",
    "procedural": "syntax",  # token codec and abstract macro host interface
    "token_output": "lex", "literal_output": "literal", "tree_output": "syntax",
    "ast_output": "syntax", "macros": "expand", "names": "resolve", "backend": "lowir",
}
NESTED_PHASES = {
    ("names", "expansion"): "expand",
    # These two modules resolve macro imports and paths against the
    # authenticated dependency graph before expansion selects a definition.
    ("names", "expansion", "imported"): "resolve",
    ("names", "expansion", "paths"): "resolve",
    ("names", "types"): "sema",
    ("names", "types", "store"): "types",
    ("names", "types", "constants"): "const_eval",
    ("names", "types", "ir"): "body",
    # The imported-body interpreter executes a constant. The region
    # coordinator runs CFG checks, promotions and the loan verifier.
    ("names", "types", "ir", "template", "constant"): "const_eval",
    ("names", "types", "ir", "build", "regions"): "pipeline",
    ("names", "types", "ir", "loans"): "borrow",
    ("names", "types", "ir", "lowir"): "lower",
    ("names", "types", "ir", "lowir", "model"): "lowir",
}


def module_phase(parts):
    for depth in range(len(parts), 1, -1):
        if phase := NESTED_PHASES.get(parts[:depth]):
            return phase
    return MODULE_PHASE.get(parts[0], parts[0])


SCOPED = {"scoped_identifier", "scoped_type_identifier"}
IMPORTS = {"use_declaration", "use_as_clause", "use_list", "use_wildcard", "scoped_use_list"}


def module_path(node, data):
    names = []
    while node is not None and node.type in SCOPED:
        names.append(node_text(node.child_by_field_name("name"), data))
        node = node.child_by_field_name("path")
    if node is not None and node.type in {"identifier", "crate", "self", "super"}:
        names.append(node_text(node, data))
    return tuple(reversed(names))


def crate_dependencies(node, data, prefix=()):
    """Classify each imported or fully qualified path at its most specific phase."""
    if node is None:
        return
    if node.type == "use_declaration":
        yield from crate_dependencies(node.child_by_field_name("argument"), data)
    elif node.type == "scoped_use_list":
        path = prefix + module_path(node.child_by_field_name("path"), data)
        yield from crate_dependencies(node.child_by_field_name("list"), data, path)
    elif node.type == "use_list":
        for child in node.named_children:
            yield from crate_dependencies(child, data, prefix)
    else:
        if node.type == "use_as_clause":
            node = node.child_by_field_name("path")
        elif node.type == "use_wildcard":
            node = next(iter(node.named_children), None)
        path = prefix + module_path(node, data)
        if len(path) > 1 and path[0] == "crate":
            yield module_phase(path[1:])


def walk(node):
    yield node
    for child in node.children:
        yield from walk(child)


def code_rows(tree):
    rows = set()
    def visit(node):
        if node.type in COMMENTS:
            return
        if not node.children:
            rows.update(range(node.start_point.row, node.end_point.row + 1))
        else:
            for child in node.children:
                visit(child)
    visit(tree)
    return rows


def node_text(node, data):
    return data[node.start_byte:node.end_byte].decode()


def nesting(node, depth=0):
    # Match arms and lexical blocks represent nested decisions/storage scopes.
    next_depth = depth + (node.type in {"block", "match_block"})
    return max([next_depth, *(nesting(child, next_depth) for child in node.children)])


# The one file that may declare and call a foreign interface: the pinned CPPGM
# LowIR library's, in the optional in-process backend bridge. Each of its
# unsafe blocks states why it is sound on the comment lines just above it.
FFI_BOUNDARY = "dev/backend-bridge/src/ffi.rs"


def lines_of(data):
    return data.decode(errors="replace").splitlines()


def justified(lines, row):
    """Whether the comment lines directly above `row` hold a SAFETY: note."""
    above = row - 1
    while above >= 0 and lines[above].lstrip().startswith("//"):
        if lines[above].lstrip().startswith("// SAFETY:"):
            return True
        above -= 1
    return False


# A compile-time size or alignment assertion pins rustc's `repr(Rust)` layout,
# which is unspecified and which RustGM computes differently, so in compiler
# source only the rustc-built private unit harness evaluates it.
LAYOUT_PIN = re.compile(r"\b(?:size_of|align_of)\b")


def test_only(node, data):
    """Whether the item or an item enclosing it carries `#[cfg(test)]`."""
    while node is not None:
        sibling = node.prev_sibling
        while sibling is not None and sibling.type in {"attribute_item", *COMMENTS}:
            if re.sub(r"\s+", "", node_text(sibling, data)) == "#[cfg(test)]":
                return True
            sibling = sibling.prev_sibling
        node = node.parent
    return False


def inspect_file(path, root, roles):
    data = path.read_bytes()
    relative = path.relative_to(root).as_posix()
    # Edition 2024 spells a foreign block `unsafe extern "ABI" {`, which the
    # pinned grammar cannot parse: files are parsed with that keyword blanked
    # (offsets unchanged), so such a block is the foreign module it is. Only a
    # block loses it; an `unsafe extern "ABI" fn` keeps its unsafe modifier.
    tree = PARSER.parse(re.sub(rb'\bunsafe(\s+extern\s+"[^"\n]*"\s*\{)', rb"      \1", data)).root_node
    errors = []
    if tree.has_error:
        errors.append("Rust syntax could not be audited")
    rows = code_rows(tree)
    role = roles.get(relative, "implementation")
    caps = {"implementation": 3000, "interface": 2400, "model": 1800}
    if role not in caps:
        errors.append(f"unrecognized module role: {role}")
        role = "implementation"
    if len(rows) > caps[role]:
        errors.append(f"{len(rows)} code lines exceeds {role} cap {caps[role]}")
    if re.search(r"(?:part|chunk|split)[_-]?\d", path.stem):
        errors.append("mechanical implementation fragment filename")
    if not re.fullmatch(r"[a-z][a-z0-9_]*", path.stem):
        errors.append("Rust module/file names must use snake_case")
    text = data.decode()
    parts = path.relative_to(root).with_suffix("").parts
    in_src = parts[:2] == ("dev", "src")
    owner = module_phase(parts[2:]) if in_src else None
    phase = in_src or any(part in PHASES for part in parts)
    for node in walk(tree):
        content = node_text(node, data)
        if (node.type == "const_item" and parts[:2] == ("dev", "src")
                and node_text(node.child_by_field_name("name"), data) == "_"
                and LAYOUT_PIN.search(content) and not test_only(node, data)):
            errors.append(f"line {node.start_point.row + 1}: layout assertion outside #[cfg(test)]")
        # A prefix like crate::names has a different role from a full
        # path into its nested IR modules. Check only the complete path.
        # A pub(in ...) path names an enclosing scope, not an imported item.
        if owner in ALLOWED_DEPENDENCIES and (
                node.type == "use_declaration" or
                node.type in SCOPED and node.parent.type not in SCOPED | IMPORTS | {"visibility_modifier"}):
            for dependency in sorted(set(crate_dependencies(node, data))):
                if dependency != owner and dependency not in ALLOWED_DEPENDENCIES[owner]:
                    errors.append(f"line {node.start_point.row + 1}: forbidden phase dependency {owner} -> {dependency}")
        unsafe_item = (node.type in {"function_modifiers", "impl_item", "trait_item"}
                       and re.match(r"\s*unsafe\b", content))
        if relative == FFI_BOUNDARY and node.type in {"unsafe_block", "foreign_mod_item"}:
            if node.type == "unsafe_block" and not justified(lines_of(data), node.start_point.row):
                errors.append(f"line {node.start_point.row + 1}: unsafe block lacks a // SAFETY: justification")
        elif node.type in {"unsafe_block", "foreign_mod_item"} or unsafe_item:
            errors.append(f"line {node.start_point.row + 1}: unsafe/FFI implementation is prohibited")
        if node.type in FUNCTIONS:
            length = sum(node.start_point.row <= row <= node.end_point.row for row in rows)
            dispatch = any(child.type == "match_block" and
                           sum(arm.type == "match_arm" for arm in child.named_children) >= 8
                           for child in walk(node))
            if length > (360 if dispatch else 240):
                errors.append(f"line {node.start_point.row + 1}: function/closure has {length} code lines")
            depth = max(0, nesting(node) - 1)
            if depth > 6:
                severity = "hard limit 8 exceeded" if depth > 8 else "warning threshold 6 exceeded"
                finding = f"line {node.start_point.row + 1}: nesting {depth}; {severity}"
                if depth > 8:
                    errors.append(finding)
                else:
                    print(f"{relative}: warning: {finding}")
        if node.type == "macro_invocation" and re.match(r"(?:include|include_str|include_bytes)\s*!", content):
            errors.append(f"line {node.start_point.row + 1}: include macro requires reviewed vocabulary provenance")
        if node.type in {"attribute_item", "inner_attribute_item"}:
            if re.search(r"\b(?:allow|expect)\s*\(\s*(?:warnings|clippy::(?:all|pedantic))\b", content):
                errors.append("blanket lint suppression")
            if "expect(" in content and "reason" not in content:
                errors.append("lint expectation must state a reason")
        if node.type in {"use_declaration", "scoped_identifier", "macro_invocation"}:
            compact = re.sub(r"\s+", "", content)
            scoped = re.sub(r"\s*::\s*", "::", content)
            if in_src and (re.search(r"(?:std|core)::env\b|\b(?:option_env|env)\s*!\s*[(\[{]", scoped) or
                           re.search(r"std::\s*\{[^;]*\benv\b", scoped)):
                errors.append(f"line {node.start_point.row + 1}: environment read/import under dev/src")
            if phase and (re.search(r"std::(?:process|os)|libc::|Command::", compact) or
                          re.search(r"std::\s*\{[^;]*\b(?:process|os)\b", scoped)):
                errors.append(f"line {node.start_point.row + 1}: process/platform access in a compiler phase")
    # Production code cannot look up fixtures/oracles; integration tests must be
    # able to read their course inputs. All other audits still cover test code.
    for node in walk(tree):
        if parts[:2] != ("dev", "tests") and node.type in {"string_literal", "raw_string_literal"}:
            literal = node_text(node, data)
            if re.search(r"(?:pa\d+/tests|\.ref(?:\b|\.)|cppgm-extended/dev)", literal):
                errors.append("compiler contains a fixture/reference dependency")
    lines = text.splitlines()
    normalized = []
    for row in sorted(rows):
        if row >= len(lines) or not lines[row].strip():
            continue
        line = lines[row].strip()
        score = line.count(";") + line.count("{") + line.count("}") + len(re.findall(r"\b(?:if|else|match|for|while|loop)\b", line))
        if line.count(";") >= 24 or (len(line) >= 900 and score >= 28) or (len(line) >= 1600 and score >= 18):
            errors.append(f"line {row + 1}: compressed code")
        normalized.append(re.sub(r"\s+", " ", line))
    if path.stem in {"common", "misc", "utils", "helpers"} and len(lines) > 250:
        errors.append("catch-all file exceeds 250 physical lines")
    return errors, normalized


def audit(root, cache_path=None):
    role_path = root / "scripts/rust-module-roles.json"
    roles = json.loads(role_path.read_text()) if role_path.exists() else {}
    signature = hashlib.sha256(Path(__file__).read_bytes() + json.dumps(roles, sort_keys=True).encode()
                               + version("tree-sitter").encode()
                               + version("tree-sitter-rust").encode()).hexdigest()
    cached = {}
    if cache_path is not None:
        try:
            document = json.loads(cache_path.read_text())
            if document.get("signature") == signature:
                cached = document["files"]
                if not isinstance(cached, dict):
                    cached = {}
        except (OSError, ValueError, KeyError, AttributeError):
            pass
    updated = {}
    parsed = 0
    files = sorted((root / "dev").rglob("*.rs"))
    errors = []
    windows = {}
    stems = defaultdict(list)
    for path in files:
        relative = path.relative_to(root).as_posix()
        digest = hashlib.sha256(path.read_bytes()).hexdigest()
        entry = cached.get(relative)
        if not (isinstance(entry, dict) and entry.get("sha256") == digest
                and all(isinstance(entry.get(key), list)
                        and all(isinstance(row, str) for row in entry[key])
                        for key in ("problems", "normalized"))
                and isinstance(entry.get("warnings"), str)):
            warnings = io.StringIO()
            with redirect_stdout(warnings):
                problems, normalized = inspect_file(path, root, roles)
            entry = {"sha256": digest, "problems": problems, "normalized": normalized,
                     "warnings": warnings.getvalue()}
            parsed += 1
        print(entry["warnings"], end="")
        problems, normalized = entry["problems"], entry["normalized"]
        updated[relative] = entry
        errors.extend(f"{path.relative_to(root)}: {problem}" for problem in problems)
        stems[re.split(r"[_-]", path.stem)[0]].append(path)
        for offset in range(max(0, len(normalized) - 27)):
            window = "\n".join(normalized[offset:offset + 28])
            if len(window) < 240:
                continue
            previous = windows.get(window)
            if previous and (previous[0] != path or abs(previous[1] - offset) >= 28):
                errors.append(f"{path.relative_to(root)}: duplicate 28-line code block also in {previous[0].relative_to(root)}")
                break
            windows[window] = (path, offset)
    for stem, paths in stems.items():
        if stem not in {"mod", "main", "lib"} and len(paths) >= 7:
            errors.append(f"repeated filename stem {stem}: {len(paths)} files; review ownership")
    for role in roles:
        if not (root / role).is_file():
            errors.append(f"module role names a missing file: {role}")
    for error in errors:
        print(error)
    print(f"Rust file audit: {len(files)} files; {len(errors)} findings")
    if cache_path is not None:
        cache_path.parent.mkdir(parents=True, exist_ok=True)
        temporary = cache_path.with_suffix(".tmp")
        temporary.write_text(json.dumps({"signature": signature, "files": updated}))
        temporary.replace(cache_path)
        print(f"Audit cache: parsed {parsed}; reused {len(files) - parsed}")
    return not errors


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--root", type=Path, default=Path.cwd())
    parser.add_argument("--cache", type=Path, help="content-addressed local cache; global checks still run")
    args = parser.parse_args()
    sys.exit(0 if audit(args.root.resolve(), args.cache) else 1)
