#!/usr/bin/env python3
"""Run fresh native clients of separately published source artifacts."""
import argparse
import json
import re
from hashlib import sha256
from pathlib import Path

import backend
from check_caller_location_forwarding import pinned
from check_location_role_transport import role_address
from check_source_nominal_transport import FIXTURES, ROOT, RUSTGM, source_prefix
from crate_qualification import Check


FOUNDATION = "pa31/tests/spec/source-enum-role-transport/provider.rs"
ASSEMBLY_CASES = (
    "source-integer-assembly", "source-fixed-registers", "source-memory-assembly",
    "source-wide-registers", "source-byte-registers", "source-imported-assembly",
    "source-unwinding-assembly", "source-protected-assembly", "source-clobber-registers",
)
FOREIGN_CASES = ("source-variadic-import", "source-weak-static-storage", "source-diverging-import",
                 "source-named-sysv")


def assemble_provider(check, fixture, contract, *, input_name="provider.rs"):
    features = ", ".join(contract.get("features", ()))
    attributes = "".join(f"#![{attribute}]\n" for attribute in contract.get("attributes", ()))
    source = check.folder / "provider.rs"
    boundary = contract.get("prefix_marker", '#[rustc_diagnostic_item = "Option"]')
    features = f"#![feature({features})]\n" if features else ""
    parts = [f"{features}{attributes}".encode(),
             source_prefix(contract.get("foundation", FOUNDATION), boundary)]
    tail = (fixture / input_name).read_bytes()
    for fragment in contract.get("originals", ()):
        text = (ROOT / fragment["path"]).read_bytes()[fragment["start"]:fragment["end"]]
        if sha256(text).hexdigest() != fragment["sha256"]:
            raise ValueError(f"{fragment['path']}: checked original bytes changed")
        marker = fragment["marker"].encode()
        if tail.count(marker) != 1:
            raise ValueError(f"{fixture.name}: expected one original source marker")
        tail = tail.replace(marker, text)
    appended = b"".join(b"\n" + (fixture / name).read_bytes()
                        for name in contract.get("append_sources", ()))
    source.write_bytes(b"".join(parts) + tail + appended)
    return source


def check_instructions(check, obj, required):
    if not required:
        return
    disassembly = check.run(f"{obj.stem}-disassembly", ["objdump", "-d", "-M", "intel", obj],
                            timeout=15).stdout.decode()
    for instruction in required:
        if re.search(instruction, disassembly) is None:
            raise ValueError(f"{obj.name}: expected instruction {instruction!r}")


def check_runtime_client(check, rustc, fixture, source, provider, artifact, importer, case):
    runtime = Check(check.app, check.folder / Path(case["client"]).stem)
    client = fixture / case["client"]
    expected = case["stdout"].encode()
    observer = runtime.folder / "observer.o"
    runtime.run("observer", ["cc", "-c", fixture / case["observer"], "-o", observer], timeout=15)
    pinned(runtime, rustc, source, client, observer, expected)
    if (runtime.folder / "rustc-observe.stderr").read_bytes():
        raise ValueError("pinned runtime observer wrote to stderr")
    consumer = runtime.folder / "client.lowir"
    runtime.run("client", [*importer, "--extern", f"base={artifact}", "-o", consumer, client], timeout=30)
    program = runtime.folder / "observe"
    backend.build_many([provider, consumer], program, native_objects=[observer])
    check_instructions(runtime, program.with_suffix(".unit-1.o"), case["required_instructions"])
    observed = runtime.run("execute", [program], timeout=15)
    if observed.stdout != expected or observed.stderr:
        raise ValueError(f"{client.name}: unexpected runtime output {observed.stdout!r}, {observed.stderr!r}")
    print(f"PASS {fixture.name}/{client.name}: {expected.decode().strip()}")


def check_local_runtime(check, rustc, fixture, prefix, fragments, case):
    source = fixture / case["root"]
    local = Check(check.app, check.folder / source.stem)
    joined = local.folder / source.name
    inputs = [*fragments, case["root"]]
    joined.write_bytes(prefix + b"\n".join((fixture / name).read_bytes() for name in inputs))
    observer = local.folder / "observer.o"
    observer_source = fixture / case["observer"]
    local.run("observer", ["cc", "-c", observer_source, "-o", observer], timeout=15)
    expected = case["stdout"].encode()
    pinned_object = local.folder / "pinned.o"
    local.run("rustc", [rustc.resolve(strict=True), "--edition=2024", "--crate-type=lib",
                       "--crate-name=base", "-Cpanic=abort", "--emit=obj",
                       "-o", pinned_object, joined], timeout=30, environment={"RUSTC_BOOTSTRAP": "1"})
    pinned_program = local.folder / "pinned"
    local.run("rustc-link", ["cc", "-DORACLE_MAIN", "-o", pinned_program,
                            observer_source, pinned_object], timeout=30)
    lowir = local.folder / "local.lowir"
    local.run("rustgm", [local.app, *RUSTGM, "--source-core", "base@assembly_local",
                         "--crate-name", "base", "--crate-disambiguator", "assembly_local",
                         "-o", lowir, joined], timeout=30)
    program = local.folder / "observe"
    backend.build_many([lowir], program, native_objects=[observer])
    check_instructions(local, program.with_suffix(".unit-0.o"), case["required_instructions"])
    for name, executable in [("rustc-execute", pinned_program), ("rustgm-execute", program)]:
        result = local.run(name, [executable], timeout=15)
        if result.stdout != expected or result.stderr:
            raise ValueError(f"{name}: unexpected runtime output {result.stdout!r}, {result.stderr!r}")
    print(f"PASS {fixture.name}/{source.name}: {expected.decode().strip()}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--case", required=True,
                        choices=("source-reference-cast-transport", "source-marker-trait-transport",
                                 "source-offset-intrinsic-transport", "source-slice-length-transport",
                                 "source-range-transport", "source-promotion-transport",
                                 "source-transmute-options-transport",
                                 "source-transmute-trait-transport",
                                 "source-contract-helper-transport",
                                 "source-fn-pointer-transport", "source-receiver-transport",
                                 "source-poll-transport", "source-cstr-transport",
                                 "source-into-future-transport", "source-async-generator-helpers",
                                 "source-async-fn-transport", "source-trait-prefix-transport",
                                 "source-trait-lifetime-transport", "source-field-transport",
                                 "source-dynamic-transport",
                                 "source-enum-policy-and-dyn-inherent",
                                 "source-fn-lifetime-transport",
                                 "source-static-aggregate-transport",
                                 "source-early-lifetime-transport",
                                 "source-private-c-import-transport",
                                 "source-conditional-cleanup",
                                 "source-pointer-lint-transport",
                                 "source-final-method-transport",
                                 "source-specialization-transport",
                                 "source-specialization-policies",
                                 "source-feature-relationships",
                                 "source-deprecated-macro-transport",
                                 "source-unwind-marker-transport",
                                 "source-rust-call-impl-transport",
                                 "source-pinned-receiver-transport",
                                 "source-internal-c-transport",
                                 "source-nested-receiver-transport",
                                 "source-const-trait-transport",
                                 "source-declared-intrinsic-transport",
                                 "source-async-drop-transport",
                                 "source-rpit-transport",
                                 "source-function-header-extensions",
                                 "source-inherent-const-and-tracked-traits",
                                 "source-free-and-inherent-const-originals",
                                 "source-nonnull-parameter-pattern",
                                 "source-generic-associated-definitions",
                                 "source-core-structural-inherents",
                                 "source-primitive-reexports",
                                 "source-internal-alias-reexports",
                                 "source-caller-site-transport",
                                 "source-extended-body-ops",
                                 "source-scoped-normalization-transport",
                                 "source-protocol-calls-transport",
                                 "source-closure-transport",
                                 "source-unsizing-and-literals-transport",
                                 "source-unchecked-const-body-transport",
                                 "source-inline-const-transport",
                                 "source-comptime-call-transport",
                                 "source-nested-item-arguments",
                                 "source-wide-scalar-transport",
                                 "source-initializer-numbering",
                                 "source-wide-cast-transport",
                                 "source-selected-projection-calls",
                                 "source-captured-callable-equalities",
                                 "source-override-late-binders",
                                 "source-shared-method-sites",
                                 "source-dispatched-call-signatures",
                                 "source-captured-protocol-requests",
                                 "source-regional-returns",
                                 "source-staged-module-constants",
                                 "source-availability-inheritance",
                                 "source-macro-module-aliases", "source-formatting-transport",
                                 "source-canonical-trait-headers", "source-derive-permissions",
                                 "source-associated-constant-default",
                                 "source-associated-result-lifetimes",
                                 "source-dyn-incompatible-marker",
                                 "source-derived-sizing-transport",
                                 "source-empty-feature-policy",
                                 "source-written-override-signatures",
                                 "source-written-family-lifetimes",
                                 "source-imported-test-removal",
                                 *ASSEMBLY_CASES, *FOREIGN_CASES))
    parser.add_argument("--app", type=Path, required=True)
    parser.add_argument("--rustc", type=Path, required=True)
    parser.add_argument("--baseline", type=Path)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    check = Check(args.app, args.out)
    fixture_root = FIXTURES
    for cases, assignment in [(ASSEMBLY_CASES, "pa42"), (FOREIGN_CASES, "pa30")]:
        if args.case in cases:
            fixture_root = ROOT / assignment / "tests/spec"
    fixture = fixture_root / args.case
    contract = json.loads((fixture / "outcomes.json").read_text())
    disambiguator = args.case.replace("-", "_")
    identity = f"base@{disambiguator}"
    source = assemble_provider(check, fixture, contract)
    client = fixture / "client.rs"
    observer_source = fixture / contract.get("observer", "observe.c")
    linker = "c++" if observer_source.suffix == ".cc" else "cc"
    panic = contract.get("panic", "abort")
    observer = check.folder / "observer.o"
    check.run("observer", [linker, "-c", observer_source, "-o", observer], timeout=15)
    expected = contract["stdout"].encode()
    oracle_source = source
    if std_prefix := contract.get("pinned_std_prefix"):
        oracle_source = check.folder / "pinned-provider.rs"
        oracle_source.write_bytes((fixture / std_prefix).read_bytes()
                                  + (fixture / "provider.rs").read_bytes())
    pinned(check, args.rustc, oracle_source, client, observer, expected, panic=panic, linker=linker,
           link_std=std_prefix is not None)
    common = [check.app, *RUSTGM, "--crate-type=lib", f"--panic={panic}"]
    exporter = [*common, "--crate-name", "base", "--crate-disambiguator", disambiguator,
                "--source-core", identity]
    artifact, provider, consumer = (check.folder / name for name in
                                    ("base.rgcrate", "provider.lowir", "client.lowir"))
    profile = contract.get("profile", "module-body-operations-v14")
    check.run("provider", [*exporter, "--source-profile", profile,
                           "--metadata-output", artifact, "-o", provider, source], timeout=30)
    importer = [*common, "--crate-name", "client", "--crate-disambiguator", f"{disambiguator}_client",
                "--source-client", identity]
    check.run("client", [*importer, "--extern", f"base={artifact}", "-o", consumer, client], timeout=30)
    if any(fragment not in consumer.read_text() for fragment in contract.get("required_lowir", ())):
        raise ValueError("required LowIR was not emitted")
    native = check.folder / "observe"
    libraries = [{"name": "stdc++", "kind": "dylib"}] if linker == "c++" else []
    backend.build_objects([provider, consumer], native, libraries=libraries, native_objects=[observer])
    observed = check.run("execute", [native], timeout=15)
    if observed.stdout != expected or observed.stderr:
        raise ValueError("the fresh native client differed from the declared stdout")
    for runtime in contract.get("runtime_clients", ()):
        check_runtime_client(check, args.rustc, fixture, source, provider, artifact, importer, runtime)
    for compiled in contract.get("compile_only_clients", ()):
        path = fixture / compiled["path"]
        label = path.stem.replace("-", "_")
        check.run(f"rustc-compile-only-{label}", [args.rustc.resolve(strict=True),
                  "--edition=2024", "-C", "panic=abort", "--crate-type=lib", "--crate-name", label,
                  "--extern", f"base={check.folder / 'libbase.rlib'}", "--emit=obj",
                  "-o", check.folder / f"pinned-{label}.o", path],
                  timeout=30, environment={"RUSTC_BOOTSTRAP": "1"})
        lowir = check.folder / f"{label}.lowir"
        check.run(f"compile-only-{label}", [*importer, "--extern", f"base={artifact}",
                  "-o", lowir, path], timeout=30)
        text = lowir.read_text()
        if any(fragment not in text for fragment in compiled["required_lowir"]):
            raise ValueError(f"{label}: required original/vector body was not emitted")
        output = check.folder / f"{label}.o"
        backend.emit_object(lowir, output, backend.load_tools(("cppgm",)))
        check_instructions(check, output, compiled.get("required_instructions", ()))
        (check.folder / f"{label}.object.sha256").write_text(sha256(output.read_bytes()).hexdigest() + "\n")
    if refusal := contract.get("older_profile"):
        old = check.folder / "old.rgcrate"
        older_options = ["--cfg", contract["older_profile_cfg"]] if "older_profile_cfg" in contract else []
        older = contract.get("older_encoder", "module-bodies-v13")
        check.run("older-profile", [*exporter, "--source-profile", older,
                                  *older_options, "--metadata-output", old, source],
                  1, [refusal], timeout=30)
        if old.exists():
            raise ValueError("older source profile published the new metadata")
    if fences := contract.get("profile_fences"):
        prefix, found, _ = source.read_bytes().partition(fences["prefix_marker"].encode())
        if not found:
            raise ValueError("profile fence has no declared source prefix")
        for name in fences["cases"]:
            stem = Path(name).stem
            fenced = check.folder / name
            fenced.write_bytes(prefix + (fixture / name).read_bytes())
            check.run(f"fence-rustc-{stem}", [args.rustc.resolve(strict=True), "--edition=2024",
                      "--crate-type=lib", "--crate-name=base", "--emit=metadata", "-o",
                      check.folder / f"{stem}.rmeta", fenced], fences["rustc_status"], fences.get("rustc", ()),
                      timeout=30, environment={"RUSTC_BOOTSTRAP": "1"})
            for profile in fences["profiles"]:
                rejected = check.folder / f"{stem}-{profile}.rgcrate"
                check.run(f"fence-{stem}-{profile}", [*exporter, "--source-profile", profile,
                          "--metadata-output", rejected, "-o", check.folder / f"{stem}.lowir",
                          fenced], fences["rustgm_status"], [fences["rustgm"]], timeout=30)
                if rejected.exists():
                    raise ValueError("rejected assembly control published metadata")
        if local := contract.get("local_runtime"):
            check_local_runtime(check, args.rustc, fixture, prefix, fences["cases"], local)
    if error := contract.get("unmarked_error"):
        marker = b"#[rustc_promotable]\n"
        text = source.read_bytes()
        if text.count(marker) != 1:
            raise ValueError("expected the source promotion declaration")
        unmarked = check.folder / "unmarked.rs"
        unmarked.write_bytes(text.replace(marker, b""))
        unmarked_artifact = check.folder / "unmarked.rgcrate"
        check.run("unmarked-provider", [*exporter, "--source-profile",
                  "module-body-operations-v14", "--metadata-output", unmarked_artifact,
                  "-o", check.folder / "unmarked.lowir", unmarked], timeout=30)
        check.run("unmarked-client", [*importer, "--extern", f"base={unmarked_artifact}",
                  client], 1, [error], timeout=30)
    if role := contract.get("foreign_role"):
        packet = bytearray(artifact.read_bytes())
        offset = role_address(packet, role.get("tag", 255), role["spelling"]) - 4
        packet[offset:offset + 4] = (1).to_bytes(4, "little")
        forged = check.folder / "foreign-role.rgcrate"
        forged.write_bytes(packet)
        check.run("foreign-role", [*importer, "--extern", f"base={forged}", client], 1,
                  [role["diagnostic"]], timeout=30)
    restrictions = contract.get("restricted_clients", [])
    if restricted := contract.get("restricted_client"):
        restrictions = [restricted, *restrictions]
    for restricted in restrictions:
        negative = fixture / restricted["path"]
        label = negative.stem
        check.run(f"restricted-rustc-{label}", [args.rustc.resolve(strict=True), "--edition=2024",
                  "--crate-type=lib", "--crate-name=client", "--emit=metadata",
                  "--extern", f"base={check.folder / 'libbase.rlib'}",
                  "-o", check.folder / f"{label}.rmeta", negative],
                  1, [restricted["rustc"]], timeout=30, environment={"RUSTC_BOOTSTRAP": "1"})
        check.run(f"restricted-client-{label}", [*importer, "--extern", f"base={artifact}", negative],
                  1, [restricted["rustgm"]], timeout=30)
    for diagnostic in contract.get("diagnostic_clients", ()):
        path = fixture / diagnostic["path"]
        label = path.stem
        expected_status = diagnostic["status"]
        rustc = check.run(
            f"diagnostic-rustc-{label}", [args.rustc.resolve(strict=True), "--edition=2024",
            "--crate-type=lib", "--crate-name=client", "--emit=metadata",
            "--extern", f"base={check.folder / 'libbase.rlib'}",
            "-o", check.folder / f"{label}.rmeta", path],
            expected_status, diagnostic.get("rustc", ()), timeout=30,
            environment={"RUSTC_BOOTSTRAP": "1"},
        )
        uncapped = [command for command in importer if command != "--cap-lints=allow"]
        rustgm = check.run(
            f"diagnostic-rustgm-{label}", [*uncapped, "--extern", f"base={artifact}",
            "-o", check.folder / f"{label}.lowir", path],
            expected_status, diagnostic.get("rustgm", ()), timeout=30,
        )
        for spelling in diagnostic.get("absent", ()):
            if spelling.encode() in rustc.stderr or spelling.encode() in rustgm.stderr:
                raise ValueError(f"{label}: unexpected diagnostic {spelling}")
    if args.baseline is not None and (refusal := contract.get("older_reader")):
        check.run("older-reader", [args.baseline.resolve(strict=True), *importer[1:],
                  "--extern", f"base={artifact}", client], 1, [refusal], timeout=30)
    print(expected.decode(), end="")


if __name__ == "__main__":
    main()
