//! The constants of the procedural-macro host protocol, shared word for word
//! by the compilation's codec (`codec.rs`) and the host's server crate
//! (`dev/proc-macro-server`), which includes this file by path. It names no
//! other item, so either crate compiles it alone.

/// The protocol version the host sends in its greeting.
pub const VERSION: u32 = 2;
/// The largest payload either side accepts.
pub const MAX_FRAME: usize = 64 << 20;
/// The deepest group nesting either side decodes.
pub const MAX_DEPTH: usize = 1024;

/// Payload tags.
pub mod tag {
    /// Compilation: run one entry.
    pub const EXPAND: u8 = 0x01;
    /// Compilation: the answer to the host's last callback.
    pub const REPLY: u8 = 0x02;
    /// Compilation: exit cleanly.
    pub const SHUTDOWN: u8 = 0x03;
    /// Host: version, identity key and entry count.
    pub const HELLO: u8 = 0x10;
    /// Host: a callback, answered by one `REPLY`.
    pub const CALL: u8 = 0x11;
    /// Host: a diagnostic or a tracked input, which has no answer.
    pub const NOTIFY: u8 = 0x12;
    /// Host: the entry's output stream.
    pub const RESULT: u8 = 0x13;
    /// Host: the entry panicked; the host aborts after this frame.
    pub const PANIC: u8 = 0x14;
}

/// The kind of an expansion request.
pub mod kind {
    pub const BANG: u8 = 0;
    pub const ATTRIBUTE: u8 = 1;
    pub const DERIVE: u8 = 2;
}

/// Notification kinds.
pub mod notify {
    pub const DIAGNOSTIC: u8 = 0;
    pub const ENVIRONMENT: u8 = 1;
    pub const PATH: u8 = 2;
}

/// Spacing flags.
pub mod spacing {
    pub const JOINT: u8 = 1;
    pub const OPEN: u8 = 2;
    pub const CAPTURE: u8 = 4;
    pub const DOC: u8 = 8;
    /// With [`DOC`]: a block comment rather than a line comment.
    pub const BLOCK: u8 = 16;
    pub const ALL: u8 = JOINT | OPEN | CAPTURE | DOC | BLOCK;
}

/// Callback methods.
pub mod call {
    pub const FROM_STR: u8 = 0;
    pub const TO_STRING: u8 = 1;
    pub const LITERAL_FROM_STR: u8 = 2;
    pub const IDENT: u8 = 3;
    pub const DEBUG: u8 = 4;
    pub const PARENT: u8 = 5;
    pub const SOURCE: u8 = 6;
    pub const BYTE_RANGE: u8 = 7;
    pub const START: u8 = 8;
    pub const END: u8 = 9;
    pub const LINE: u8 = 10;
    pub const COLUMN: u8 = 11;
    pub const FILE: u8 = 12;
    pub const LOCAL_FILE: u8 = 13;
    pub const JOIN: u8 = 14;
    pub const SUBSPAN: u8 = 15;
    pub const RESOLVED_AT: u8 = 16;
    pub const SOURCE_TEXT: u8 = 17;
}
