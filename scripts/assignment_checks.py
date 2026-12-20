"""Assignment check identities shared by the exporter, graders and self-host ladder."""
import json
import os
from pathlib import Path
import re
import shutil

from native_execution import runtime_case


CARGO_REGRESSIONS = "pa46/hosted/regressions.json"


def cargo_regressions(suite):
    """The earlier assignments own these examples and their expected outcomes."""
    plans = suite.get("fixtures") if isinstance(suite, dict) else None
    if (not isinstance(plans, list) or not plans or suite.get("schema") != 1
            or not all(isinstance(path, str) and
                       re.fullmatch(r"pa[1-9][0-9]*/tests/hosted-[a-z0-9-]+\.json", path)
                       for path in plans)
            or len(set(plans)) != len(plans)):
        raise ValueError("expected distinct hosted fixture manifests in " + CARGO_REGRESSIONS)
    return plans


def host_rows(outcomes, families):
    names = [f"{family}/{case['name']}" for family in ("scripts", "macros", "expansions", "programs")
             for case in outcomes[family] if family in families]
    if "scripts/pa34-driver" in names:
        names.append("scripts/pa34-driver-replay")
    if "identity" in families:
        names.append("identity/host-keys")
    if "scaling" in families:
        names.append("scaling/echo")
    if not names or len(set(names)) != len(names):
        raise ValueError("host-tools suite requires distinct, nonempty case identities")
    return sorted(names)


def expected(root, stage, kind):
    if kind == "text":
        manifest = json.loads((root / stage / "tests/manifest.json").read_bytes())
        return [case["path"] for case in manifest["cases"]]
    if kind == "consumers":
        import grade_consumers
        return [case["name"] for case in grade_consumers.load_suite(root, stage)[1]["cases"]]
    if kind == "host-tools":
        suite = json.loads((root / stage / "tests/suite.json").read_bytes())
        return host_rows(json.loads((root / stage / suite["outcomes"]).read_bytes()), suite["families"])
    if kind == "cargo":
        suite = json.loads((root / stage / "tests/suite.json").read_bytes())
        import grade_cargo
        return grade_cargo.expected_rows(json.loads((root / stage / suite["outcomes"]).read_bytes()))
    raise ValueError(f"unknown case family {kind}")


def case_id(kind, row):
    if kind == "text":
        return row["path"]
    if kind in ("host-tools", "cargo"):
        return f"{row['family']}/{row['name']}"
    return row["name"]


def verify_results(root, stage, kind, report, app, sha, expected_ids):
    """A passing process alone cannot establish an exhaustive grade."""
    if (report.get("stage") != stage or report.get("scope") != "full"
            or report.get("passed") is not True or report.get("app_sha256") != sha
            or report.get("app") != str(app)):
        raise ValueError(f"{stage} missing complete evidence for {app}")
    if kind in ("host-tools", "cargo"):
        suite = json.loads((root / stage / "tests/suite.json").read_bytes())
        if report.get("families") != sorted(suite["families"]):
            raise ValueError(f"{stage} incomplete {kind} families")
    if kind == "text" and (report["bless"] or report["command"][0] != str(app)):
        raise ValueError(f"{stage} requires a comparison with the current compiler")
    rows = report["rows" if kind in ("host-tools", "cargo") else "cases"]
    if kind == "text" and (root / "export.json").is_file():
        manifest = json.loads((root / stage / "tests/manifest.json").read_bytes())
        required = {case["path"] for case in manifest["cases"]
                    if runtime_case(stage, case.get("mode", manifest["mode"]), case)}
        if {row["path"] for row in rows if row.get("comparison") == "native"} != required:
            raise ValueError(f"{stage} missing or unexpected native execution evidence")
    ids = [case_id(kind, row) for row in rows]
    if (not ids or len(set(ids)) != len(ids) or sorted(ids) != sorted(expected_ids)
            or any(row["passed"] is not True or row.get("errors") or row.get("error") for row in rows)):
        raise ValueError(f"{stage} missing, duplicate or failing {kind} cases")


def contract(root, entry, declared):
    stage = entry["path"]
    kind = entry.get("suite_kind", "text")
    ordinary = [] if kind == "self-hosting" else [kind]
    ordinary += {
        "pa34": ["driver"], "pa40": ["native"], "pa41": ["native"],
        "pa42": ["targets", "hosted"], "pa43": ["hosted"],
        "pa44": ["hosted", "source-transport"], "pa45": ["hosted"],
    }.get(stage, [])
    required = list(ordinary)
    if stage in ("pa37", "pa45"):
        required.append("self-hosting")
    gates = {}
    for gate in required:
        target = {"host-tools": "test", "consumers": "test", "cargo": "test",
                  "self-hosting": "test" if stage == "pa37" else "test-self-hosting"}.get(gate, f"test-{gate}")
        details = {"target": target, "count": 1, "unit": "gate"}
        if gate == kind:
            details.update(declared=declared, unit="cases")
            if kind in ("host-tools", "cargo"):
                details["case_ids"] = expected(root, stage, kind)
            details["count"] = len(details.get("case_ids", [])) or declared
        if gate == "native" and stage == "pa40":
            tests = root / stage / "tests"
            foreign = json.loads((tests / "manifest.json").read_bytes())["cases"]
            std = json.loads((tests / "spec/native-unwind/stdlib-unwind.json").read_bytes())
            ids = [f"{c['path']}#{i}" for c in foreign for i, _ in enumerate(c.get("unwind_execution", []))]
            ids += [c["case"] for c in std["cases"]] + ["macro-unwind"]
            ids += [f"dependency/{c['case']}" for c in std["dependency"]["cases"]]
            details.update(count=len(ids), unit="cases", case_ids=ids)
        if gate == "hosted":
            manifests = sorted((root / stage / "tests").glob("hosted-*.json"))
            details.update(count=len(manifests), unit="fixtures", case_ids=[f"{stage}-{path.stem}" for path in manifests])
            if stage == "pa42":
                details["execution"] = "compile-all-run-supported"
        if gate == "self-hosting":
            details.update(optimization=3, artifacts=["object", "lowir"],
                           ladder="pa1-pa24" if stage == "pa37" else "complete",
                           checks=["stage1", "ladder", "stage2", "compare", "negative-controls"])
        gates[gate] = details
    return {"ordinary": ordinary, "full": required, "gates": gates,
            "progress": ordinary[:1] or ["stage1"]}


def verification(root, entries, counts):
    stages = {entry["path"]: contract(root, entry, counts[entry["path"]]) for entry in entries}
    if "pa37" in stages:
        gate = stages["pa37"]["gates"]["self-hosting"]
        gate["ladder_checks"] = [f"text:pa{i}" for i in range(1, 25)]
    if "pa45" in stages:
        # Derive the required stage 1 checks independently from the driver's plan.
        # The outer self-hosting test supplies both generations and the comparison.
        extras = {
            ("pa40", "native"): "hosted:pa40-unwind",
            ("pa41", "native"): "hosted:pa41-editions",
            ("pa42", "targets"): "hosted:pa42-target-intrinsics",
            ("pa42", "hosted"): "hosted:pa42-fixtures",
            ("pa43", "hosted"): "hosted:pa43-async",
            ("pa44", "hosted"): "hosted:pa44-fixtures",
            ("pa44", "source-transport"): "hosted:pa44-source-transport",
            ("pa45", "hosted"): "hosted:pa45-fixtures",
        }
        gate = stages["pa45"]["gates"]["self-hosting"]
        gate["ladder_checks"] = sorted(extras.get((stage, check), f"{check}:{stage}")
                                       for stage, details in stages.items() for check in details["ordinary"])
    return {"schema": 1, "driver": "scripts/verify_assignment.py", "stages": stages}


def read_results(folder):
    paths = list(Path(folder).glob("*/[0-9]*/results.json"))
    if len(paths) != 1:
        raise ValueError(f"expected one fresh grader receipt under {folder}")
    return paths[0], json.loads(paths[0].read_bytes())


def retire_passed_work(folder, stage):
    """Discard only a fresh grader's successful scratch, never its shared host-tool cache."""
    base = folder / stage
    if base.is_symlink() or (folder / ".keep-artifacts").exists():
        return
    for run in base.glob("[0-9]*"):
        if (not run.name.isdecimal() or run.is_symlink() or not run.is_dir()
                or (run / ".keep-artifacts").exists()):
            continue
        receipt = run / "results.json"
        if not receipt.is_file() or receipt.is_symlink():
            continue
        data = json.loads(receipt.read_bytes())
        if data.get("stage") != stage or data.get("passed") is not True:
            continue
        for child in run.iterdir():
            if child == receipt:
                continue
            if child.is_symlink() or child.is_file():
                child.unlink()
            elif not any(child.rglob(".keep-artifacts")):
                shutil.rmtree(child)

def coverage(row):
    if path := os.environ.get("RUSTGM_COVERAGE_FILE"):
        with Path(path).open("a") as stream:
            stream.write(json.dumps(row) + "\n")


def read_coverage(directory):
    path = directory / "coverage.jsonl"
    return [json.loads(line) for line in path.read_text().splitlines()] if path.is_file() else []


def verify_coverage(records, expected_ids):
    ids = []
    for graph in records:
        if graph.get("failed"):
            raise ValueError("coverage reports a failed case")
        ids.extend(graph["executed"])
        ids.extend(graph["compile_only"])
        ids.extend(graph.get("rejected", []))
    if not ids or sorted(ids) != sorted(expected_ids):
        raise ValueError("incomplete or duplicate runtime coverage")
