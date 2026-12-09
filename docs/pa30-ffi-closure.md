# PA30 foreign representation and callable closure

This component covers the retained Linux x86-64 foreign-interface inventory.
The course manifest fixes the exact LowIR, error and executable contracts.
Opaque foreign objects retain distinct declaration identities without acquiring
a layout. The aggregate cases check packing, nested unions, enumeration tags,
transparent wrappers, the backend's empty-object boundary, and exported
interior-mutable storage. Native observers compare the fields, values and
linker symbols rather than relying on a Rust caller to mirror the same mistake.

The ordinary metadata case compiles the provider separately. A fresh consumer
reads the provider's typed aggregate and its SysV and SysV-unwind function
pointers. The ordinary profile preserves the old encoding for other functions.
Wrong calling conventions and removal of the named ABI marker fail. The host
observer checks integer and SSE register transfer, a normal result, and the
original C++ exception crossing the Rust frames.

The original variadic cursor clone has independent live cursors over mixed
register arguments and spills. The source artifact cases separately cover
generic variadic calls, exact imported conventions and weak storage. None of
these transport decisions adds const permission or native support for another
target. Generic nominal and value transport remain in their own units.

- [Retained course manifest](../pa30/tests/units/ffi-closure.json)
- [Ordinary named ABI observer](../pa30/tests/spec/named-sysv-artifact/outcomes.json)
- [Original named ABI source observer](../pa30/tests/spec/source-named-sysv/outcomes.json)
- [Original variadic source observer](../pa30/tests/spec/source-variadic-import/outcomes.json)
