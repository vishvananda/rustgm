# PA36 build-script fixtures

[The outcomes](outcomes.json) declare the six scripts and the generated
library client. PA34 supplies [the driver package](../../pa34/tests/build-driver/gen_lib).
Run the driver twice with your compiler's script. The directives fixture
also exercises files below a nested output directory. The other local
scripts exercise a nonzero exit and a panic.

The pinned toolchain records the six script results and the program output
in [oracles](oracles/). The [receipt](oracles.json) binds them to the
declared outcomes. Use `scripts/host_tools_oracle.py --stage pa36 --record`
in the maintainer checkout after independently checking a changed contract.
