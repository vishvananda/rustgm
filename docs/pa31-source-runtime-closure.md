# PA31 compiler runtime and source callables

Reached source calls retain their const and runtime boundary. The actual
conditional inputs are opened in the current caller, including two
independently borrowed operands. Native execution still calls the distinct
runtime callback. A generic const derive retains its actual source Clone
implementation and its proved receiver opening.

The checked original panic and assertion helpers execute through their
source formatting and const panic handlers. The compile-time faults are
separate from the native formatted result. Original drop and Box tests
observe owned and wide cleanup, while fresh artifact clients qualify
conditional cleanup and nested generic field offsets. Native and const
observers both check the imported offsets.

- [Retained course contract](../pa31/tests/units/source-runtime.json)
- [Two-borrow source selector](../pa31/tests/hosted-two-borrowed-selector.json)
- [Generic const Clone](../pa26/tests/hosted-retained-derive-const-clone.json)
- [Original formatted const panic](../pa26/tests/hosted-const-panic-fault.json)
- [Conditional cleanup transport](../pa31/tests/spec/source-conditional-cleanup/outcomes.json)
- [Nested offset transport](../pa31/tests/spec/source-offset-of/transport/outcomes.json)
