"""PA34 guest environment, with and without optional values."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path.cwd() / "scripts"))
import backend
import setup_rust_src
import grade_consumers as consumers

ROOT = Path(__file__).resolve().parent / "pa34-env"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, required=True)
    parser.add_argument("--work", type=Path, required=True)
    args = parser.parse_args()
    args.work.mkdir(parents=True, exist_ok=True)
    library = setup_rust_src.ensure_rust_library()
    tools = backend.load_tools(("cppgm",))
    ambient = {k: v for k, v in os.environ.items() if not k.startswith("PA34_")}
    ambient.update(PA34_ROOT_ONLY="r", PA34_SHARED="proc")
    g1 = dict(PA34_M="gone", PA34_E="", PA34_SHARED="gsh", PA34_DIR=str(ROOT / "data"))
    g2 = dict(PA34_M="gtwo")
    rows = []
    for optional in (False, True):
        src = ROOT / "opt" if optional else ROOT
        with tempfile.TemporaryDirectory(dir=args.work) as tmp:
            dest = Path(tmp)
            gm = [args.app, "--emit-lowir", "--edition=2024", "--cap-lints=allow",
                  "--crate-name", "core", "--crate-disambiguator", consumers.CORE_DISAMBIGUATOR,
                  "--source-core", consumers.CORE_IDENTITY, *consumers.SOURCE_LIMITS,
                  "--cfg", 'feature="nightly"']
            for crate, settings in [("g1", g1), ("g2", g2)]:
                gm.extend(["--source-guest", f"{crate}@2021={src}/{crate}.rs"])
                for key, value in settings.items():
                    gm.extend(["--source-guest-env", f"{crate}={key}={value}"])
                gm.extend(["--source-guest-cfg", crate])
                rustc = ["rustup", "run", "1.98.0", "rustc", "--edition=2021", "--crate-type=lib",
                         "--crate-name", crate, src / (crate + ".rs"), "-o", dest / f"lib{crate}.rlib"]
                if crate == "g2":
                    rustc += ["--extern", f"g1={dest}/libg1.rlib"]
                subprocess.run(rustc, env={**ambient, **settings}, timeout=45, check=True)
            probe = ('fn main(){assert_eq!((g1::m(),g2::m(),g1::sh(),g2::sh(),g2::r()),'
                     '("gone","gtwo","gsh","proc","r"));')
            if optional:
                probe += 'assert_eq!(&g1::O,b"AaD"); assert_eq!(&g2::O,b"bE");'
            subprocess.run(["rustup", "run", "1.98.0", "rustc", "-L", dest, "--edition=2024",
                            "--extern", f"g1={dest}/libg1.rlib", "--extern", f"g2={dest}/libg2.rlib",
                            "-", "-o", dest / "probe"], input=(probe + "}").encode(),
                           env=ambient, timeout=45, check=True)
            subprocess.run([dest / "probe"], timeout=10, check=True)
            # The no_std client sums the six string lengths and the optional
            # bytes. The process exit code observes the low eight bits.
            strings = [b"gone", b"gsh", (ROOT / "data/data.txt").read_bytes(), b"gtwo", b"proc", b"r"]
            expected = (sum(map(len, strings)) + (sum(b"AaDbE") if optional else 0)) % 256
            ir, obj, links = dest / "out.lowir", dest / "out.o", dest / "links.json"
            gm.extend(["--source-guest", f"app@2024={src}/app.rs",
                       "--native-links-output", links, "-o", ir, library / "core/src/lib.rs"])
            child = subprocess.run(gm, capture_output=True, env=ambient, timeout=120)
            row = dict(optional=optional, rustc_oracle=True, rustgm_compile=child.returncode,
                       stderr=child.stderr.decode(errors="replace")[:350], expected=expected, passed=False)
            rows.append(row)
            if child.returncode:
                continue
            try:
                backend.emit_object(ir, obj, tools)
                client = dest / "client"
                consumers.link_executable([obj], links, client, tools)
                run = subprocess.run([client], capture_output=True, env=ambient, timeout=10)
                row["actual"] = run.returncode
                row["passed"] = run.returncode == expected and not run.stdout and not run.stderr
            except (OSError, ValueError, subprocess.SubprocessError) as error:
                row["error"] = str(error)[:350]
    (args.work / "env.json").write_text(json.dumps(rows, indent=2) + "\n")
    print(rows)
    return int(any(not row["passed"] for row in rows))


if __name__ == "__main__":
    raise SystemExit(main())
