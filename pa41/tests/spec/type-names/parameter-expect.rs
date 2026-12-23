#![deny(unfulfilled_lint_expectations)]

#[expect(non_camel_case_types)]
struct Store<t> {
    value: t,
}
