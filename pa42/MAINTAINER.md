# PA42 maintainer notes

## Released components

| Component | Course manifest | Cases | Release record |
| --- | --- | --- | --- |
| `target-features` | [target-features.json](tests/units/target-features.json) | 40 | [Declaration and call checks](../docs/pa42-target-features-release.md) |

Run `python3 scripts/course.py pa42 --unit target-features --app BIN` with
the compiler binary. The independent metadata and executable checks use the
same component selection in `scripts/check_syntax.py` and
`scripts/check_native.py`.

The whole assignment remains planned. Native assembly checkpoints and exact
upstream consumers are listed in [the fixture notes](tests/README.md).
