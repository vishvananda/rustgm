"""Exercise the maintainer CLI's counting views against a prebuilt compiler."""
import argparse
from pathlib import Path
import subprocess
import tempfile


SOURCE = b"fn main(){let x = 1u8; match x { 0 => (), _ => () }}\n"
SYNTAX = ("tokens", "literals", "token-trees", "ast", "crate-ast", "expanded")
CRATE = ("names", "expanded-crate", "types", "semantics", "trait-semantics",
         "generic-semantics", "layouts", "patterns", "body-ir", "ownership",
         "regions", "loans", "constants", "lowir")


def invoke(app, options, source, status=0):
    result = subprocess.run([app, *options], input=source, capture_output=True, timeout=30)
    if result.returncode != status or (status and (result.stdout or not result.stderr)):
        raise ValueError(f"{options} returned {result.returncode}, expected {status}: "
                         f"{result.stdout[:120]!r} {result.stderr[:500]!r}")
    return result


def check(app, stage, folder):
    source = b"1 + 2" if stage == "ast" else SOURCE
    emitted = invoke(app, [f"--emit-{stage}"], source)
    count = f"--count-{stage}"
    summary = invoke(app, [count], source)
    if (not summary.stdout.strip() or len(summary.stdout.splitlines()) != 1
            or summary.stderr != emitted.stderr):
        raise ValueError(f"{stage} did not produce one summary with unchanged diagnostics")
    if stage in SYNTAX:
        if not summary.stdout.endswith(f" bytes {len(source)}\n".encode()):
            raise ValueError(f"wrong byte count for {stage}")
    elif stage == "lowir":
        sizes = dict(field.split(b"=") for field in summary.stdout.split())
        if any(int(sizes[key]) < 1 for key in (b"procedures", b"bodies", b"blocks")):
            raise ValueError(f"wrong LowIR counts: {summary.stdout!r}")
    else:
        prefix = b"end-expanded-crate " if stage == "expanded-crate" else b"eof "
        if emitted.stdout.splitlines()[-1] != prefix + summary.stdout.rstrip():
            raise ValueError(f"{stage} count differs from listing footer: {summary.stdout!r}")
    path = folder / "summary"
    path.unlink(missing_ok=True)
    saved = invoke(app, [count, "-o", path], source)
    if saved.stdout or path.read_bytes() != summary.stdout:
        raise ValueError(f"{stage} failed to route counts to -o")
    invalid = b'"'
    failed = invoke(app, [f"--emit-{stage}"], invalid, 1)
    rejected = invoke(app, [count], invalid, 1)
    if rejected.stderr != failed.stderr:
        raise ValueError(f"{stage} changed diagnostics while counting")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, required=True)
    parser.add_argument("--work", type=Path, required=True)
    args = parser.parse_args()
    args.work.mkdir(exist_ok=True, parents=True)
    app = args.app.resolve(strict=True)
    with tempfile.TemporaryDirectory(dir=args.work) as directory:
        for stage in (*SYNTAX, *CRATE):
            check(app, stage, Path(directory))
        for options in (["--count-object"], ["--count-types", "--emit-types"],
                        ["--count-lowir", "--metadata-output", Path(directory) / "meta"]):
            invoke(app, options, SOURCE, 2)
    print(f"Verified {len(SYNTAX) + len(CRATE)} count views and invalid option combinations")


if __name__ == "__main__":
    main()
