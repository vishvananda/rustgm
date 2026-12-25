//! Isolated C interface for the pinned CPPGM backend.
#![expect(
    unsafe_code,
    reason = "the pinned CPPGM ABI requires a C loader and module calls"
)]

#[cfg(bridge_handshake)]
pub use handshake::*;

pub use native::open;
mod native {
    use rustgm::backend::{
        Alternative, ArgumentFact, Assembly, Backend, Bits, Body, Boundary, Data, Group,
        Instruction, NO_ID, Operand, Parameter, Piece, Register, SectionLayout, Slot, Value, count,
    };
    use std::ffi::{CStr, CString, c_char, c_int, c_void};
    use std::io;
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::ptr::{self, NonNull};
    use std::slice;

    // The Linux x86-64 library entry in backend.lock.json.
    const PIN_HASH: &str = "6b612c863780851db7d618c34077013f142374fd8f9e451c89b9e2b8f0606e64";
    const PIN_DIR: &str = "obj/backend/pins";
    const PIN_FILE: &str = "liburc_c_api.so";
    const VERSION: &[u8] = b"0.15.8";
    const ABI: u32 = 6;
    const CODE_PIC: u32 = 1;
    const COMPILE_FUNCTION_SECTIONS: u32 = 1;
    const COMPILE_DATA_SECTIONS: u32 = 2;

    #[repr(C)]
    struct AssemblyView {
        dialect: u8,
        memory: u8,
        properties: u16,
        state_read: u32,
        state_write: u32,
        argument_count: u32,
        location: *const c_void,
        text: *const c_char,
        operands: *const Operand,
        alternatives: *const Alternative,
        groups: *const Group,
        registers: *const Register,
        immediates: *const c_void,
        pieces: *const Piece,
        clobbers: *const Register,
        text_size: u32,
        operand_count: u32,
        alternative_count: u32,
        group_count: u32,
        register_count: u32,
        immediate_count: u32,
        piece_count: u32,
        clobber_count: u32,
    }

    const _: () = {
        assert!(size_of::<AssemblyView>() == 120);
        assert!(size_of::<Register>() == 8);
        assert!(size_of::<Piece>() == 20);
        assert!(size_of::<Operand>() == 32);
        assert!(size_of::<Alternative>() == 20);
    };

    #[repr(C)]
    #[derive(Default)]
    struct Counts {
        instructions: u32,
        operands: u32,
        literals: u32,
        slots: u32,
        blocks: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct Buffers {
        instructions: *mut Instruction,
        operands: *mut Value,
        literals: *mut Bits,
        slots: *mut Slot,
        layout: *mut u32,
        capacity: Counts,
    }

    const _: () = {
        assert!(size_of::<Value>() == 8);
        assert!(size_of::<Bits>() == 16);
        assert!(size_of::<Instruction>() == 64);
        assert!(size_of::<Slot>() == 16);
        assert!(size_of::<Counts>() == 20);
        assert!(size_of::<Buffers>() == 64);
        assert!(size_of::<Parameter>() == 24);
        assert!(size_of::<Boundary>() == 12);
        assert!(size_of::<ArgumentFact>() == 16);
        assert!(size_of::<Data>() == 40);
    };

    unsafe extern "C" {
        fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, name: *const c_char) -> *mut c_void;
        fn dlclose(handle: *mut c_void) -> c_int;
        fn dlerror() -> *const c_char;
    }

    struct Library(NonNull<c_void>);

    struct JsonCursor<'a> {
        bytes: &'a [u8],
        pos: usize,
    }

    impl<'a> JsonCursor<'a> {
        fn new(text: &'a str) -> Self {
            Self {
                bytes: text.as_bytes(),
                pos: 0,
            }
        }

        fn skip_ws(&mut self) {
            while let Some(&b) = self.bytes.get(self.pos) {
                if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
                    self.pos += 1;
                } else {
                    break;
                }
            }
        }

        fn peek(&self) -> Option<u8> {
            self.bytes.get(self.pos).copied()
        }

        fn next_byte(&mut self) -> Option<u8> {
            let b = self.peek()?;
            self.pos += 1;
            Some(b)
        }

        fn hex4(&mut self) -> Option<u16> {
            let slice = self.bytes.get(self.pos..self.pos + 4)?;
            let text = std::str::from_utf8(slice).ok()?;
            let code = u16::from_str_radix(text, 16).ok()?;
            self.pos += 4;
            Some(code)
        }

        fn parse_unicode_escape(&mut self) -> Option<char> {
            let first = self.hex4()?;
            if (0xD800..=0xDBFF).contains(&first) {
                if self.next_byte()? != b'\\' || self.next_byte()? != b'u' {
                    return None;
                }
                let second = self.hex4()?;
                if !(0xDC00..=0xDFFF).contains(&second) {
                    return None;
                }
                let scalar =
                    0x10000 + ((u32::from(first) - 0xD800) << 10) + (u32::from(second) - 0xDC00);
                char::from_u32(scalar)
            } else {
                char::from_u32(u32::from(first))
            }
        }

        fn parse_string(&mut self) -> Option<String> {
            if self.next_byte()? != b'"' {
                return None;
            }
            let mut out = String::new();
            let mut chunk_start = self.pos;
            while let Some(&b) = self.bytes.get(self.pos) {
                match b {
                    b'"' => {
                        let tail = std::str::from_utf8(&self.bytes[chunk_start..self.pos]).ok()?;
                        out.push_str(tail);
                        self.pos += 1;
                        return Some(out);
                    }
                    b'\\' => {
                        let prefix =
                            std::str::from_utf8(&self.bytes[chunk_start..self.pos]).ok()?;
                        out.push_str(prefix);
                        self.pos += 1;
                        match self.next_byte()? {
                            b'"' => out.push('"'),
                            b'\\' => out.push('\\'),
                            b'/' => out.push('/'),
                            b'b' => out.push('\u{0008}'),
                            b'f' => out.push('\u{000C}'),
                            b'n' => out.push('\n'),
                            b'r' => out.push('\r'),
                            b't' => out.push('\t'),
                            b'u' => out.push(self.parse_unicode_escape()?),
                            _ => return None,
                        }
                        chunk_start = self.pos;
                    }
                    0x00..=0x1F => return None,
                    _ => self.pos += 1,
                }
            }
            None
        }

        fn skip_value(&mut self) -> Option<()> {
            self.skip_ws();
            match self.peek()? {
                b'"' => {
                    self.parse_string()?;
                    Some(())
                }
                b'{' => {
                    self.pos += 1;
                    self.skip_ws();
                    if self.peek() == Some(b'}') {
                        self.pos += 1;
                        return Some(());
                    }
                    loop {
                        self.skip_ws();
                        self.parse_string()?;
                        self.skip_ws();
                        if self.next_byte()? != b':' {
                            return None;
                        }
                        self.skip_value()?;
                        self.skip_ws();
                        match self.next_byte()? {
                            b',' => {}
                            b'}' => return Some(()),
                            _ => return None,
                        }
                    }
                }
                b'[' => {
                    self.pos += 1;
                    self.skip_ws();
                    if self.peek() == Some(b']') {
                        self.pos += 1;
                        return Some(());
                    }
                    loop {
                        self.skip_value()?;
                        self.skip_ws();
                        match self.next_byte()? {
                            b',' => {}
                            b']' => return Some(()),
                            _ => return None,
                        }
                    }
                }
                _ => {
                    let start = self.pos;
                    while let Some(&b) = self.bytes.get(self.pos) {
                        if matches!(b, b',' | b'}' | b']' | b' ' | b'\t' | b'\r' | b'\n') {
                            break;
                        }
                        self.pos += 1;
                    }
                    (self.pos > start).then_some(())
                }
            }
        }
    }

    fn json_object_string_field(text: &str, key: &str) -> Option<String> {
        let mut cursor = JsonCursor::new(text);
        cursor.skip_ws();
        if cursor.next_byte()? != b'{' {
            return None;
        }
        cursor.skip_ws();
        if cursor.peek() == Some(b'}') {
            return None;
        }
        loop {
            cursor.skip_ws();
            let field = cursor.parse_string()?;
            cursor.skip_ws();
            if cursor.next_byte()? != b':' {
                return None;
            }
            cursor.skip_ws();
            if field == key {
                return cursor.parse_string();
            }
            cursor.skip_value()?;
            cursor.skip_ws();
            match cursor.next_byte()? {
                b',' => {}
                _ => return None,
            }
        }
    }

    fn pin_in_dir(dir: &Path) -> PathBuf {
        dir.join(PIN_DIR).join(PIN_HASH).join(PIN_FILE)
    }

    fn locate_pin() -> io::Result<PathBuf> {
        let exe = std::env::current_exe()?;
        let ancestors = || {
            exe.ancestors().chain(
                option_env!("CARGO_MANIFEST_DIR")
                    .into_iter()
                    .flat_map(|dir| Path::new(dir).ancestors()),
            )
        };
        if let Some(path) = ancestors().find_map(|dir| {
            let path = pin_in_dir(dir);
            path.is_file().then_some(path)
        }) {
            return Ok(path);
        }
        // An installed sysroot in a git worktree records the shared pin root
        // through its text-backend path; derive the verified pinned library
        // beside it using the exact PIN_HASH.
        if let Some(sysroot) = exe.parent().and_then(Path::parent)
            && let Ok(text) =
                std::fs::read_to_string(sysroot.join("lib/rustlib/rustgm/text-backend"))
            && let Some(line) = text.lines().next().filter(|line| !line.is_empty())
            && let Some(pins) = Path::new(line).parent().and_then(Path::parent)
        {
            let path = pins.join(PIN_HASH).join(PIN_FILE);
            if path.is_file() {
                return Ok(path);
            }
        }
        if let Some(path) = ancestors().find_map(|dir| {
            let text = std::fs::read_to_string(dir.join("backend.local.json")).ok()?;
            let folder_text = json_object_string_field(&text, "library")?;
            let folder = Path::new(&folder_text);
            if folder.file_name() != Some(std::ffi::OsStr::new(PIN_HASH)) {
                return None;
            }
            let path = folder.join(PIN_FILE);
            path.is_file().then_some(path)
        }) {
            return Ok(path);
        }
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            "pinned CPPGM library is missing, run python3 scripts/setup_backend.py",
        ))
    }

    #[cfg(test)]
    mod discovery_tests {
        use super::{PIN_FILE, PIN_HASH, json_object_string_field, pin_in_dir};
        use std::path::Path;

        #[test]
        fn pin_path_uses_single_hash_constant() {
            let path = pin_in_dir(Path::new("/repo"));
            assert_eq!(
                path,
                Path::new("/repo")
                    .join("obj/backend/pins")
                    .join(PIN_HASH)
                    .join(PIN_FILE)
            );
        }

        #[test]
        fn json_field_decodes_escapes_and_ignores_nested_keys() {
            let doc = r#"{
                "nested": { "library": "/wrong/path" },
                "note": "\"library\": \"/also/wrong\"",
                "library": "/mnt/c\\u0020dir/\"quoted\"/pins/6b612c86"
            }"#;
            assert_eq!(
                json_object_string_field(doc, "library").as_deref(),
                Some("/mnt/c\\u0020dir/\"quoted\"/pins/6b612c86")
            );
            let unicode = r#"{"library": "/tmp/a\u002fb/c\\d/\uD83D\uDE00"}"#;
            assert_eq!(
                json_object_string_field(unicode, "library").as_deref(),
                Some("/tmp/a/b/c\\d/\u{1F600}")
            );
            assert_eq!(json_object_string_field(r#"{"other": 1}"#, "library"), None);
        }
    }

    impl Library {
        fn open() -> io::Result<Self> {
            let path = locate_pin()?;
            let path = CString::new(path.as_os_str().as_bytes()).map_err(io::Error::other)?;
            // RTLD_NOW checks relocations before any of the entry points can be called.
            // SAFETY: The CString holds a terminated path through dlopen and 2 is RTLD_NOW on Linux.
            let handle = unsafe { dlopen(path.as_ptr(), 2) };
            NonNull::new(handle).map(Self).ok_or_else(|| {
                // SAFETY: dlerror takes no arguments and reports the failure on this thread.
                let error = unsafe { dlerror() };
                if error.is_null() {
                    return io::Error::other("cannot load CPPGM");
                }
                io::Error::other(
                    // SAFETY: The checked, non-null loader message remains valid until the next loader call.
                    unsafe { CStr::from_ptr(error) }
                        .to_string_lossy()
                        .into_owned(),
                )
            })
        }

        fn symbol(&self, name: &CStr) -> io::Result<NonNull<c_void>> {
            // SAFETY: The handle is live and name is terminated for the duration of dlsym.
            NonNull::new(unsafe { dlsym(self.0.as_ptr(), name.as_ptr()) }).ok_or_else(|| {
                io::Error::other(format!(
                    "missing CPPGM entry point {}",
                    name.to_string_lossy()
                ))
            })
        }
    }

    impl Drop for Library {
        fn drop(&mut self) {
            // SAFETY: This is the single owner of a successful dlopen. All modules have been freed.
            unsafe {
                dlclose(self.0.as_ptr());
            }
        }
    }

    type Module = *mut c_void;

    macro_rules! api {
    ($($name:ident($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        struct Api {
            $($name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)*
            _library: Library,
        }

        impl Api {
            fn load() -> io::Result<Self> {
                let library = Library::open()?;
                Ok(Self {
                    // SAFETY: Each signature below is the corresponding pinned ABI 6 C prototype. Api retains the handle.
                    $($name: unsafe {
                        let name = CStr::from_bytes_with_nul(concat!("cppgm_lowir_", stringify!($name), "\0").as_bytes()).map_err(io::Error::other)?;
                        std::mem::transmute::<*mut c_void, unsafe extern "C" fn($($arg),*) $(-> $ret)?>(library.symbol(name)?.as_ptr())
                    },)*
                    _library: library,
                })
            }
        }
    };
}

    api! {
        abi_version() -> u32;
        version() -> *const c_char;
        create(u32, u32) -> Module;
        destroy(Module);
        error(Module) -> *const c_char;
        symbol(Module, *const c_char, u32) -> u32;
        symbol_fact(Module, u32, u32, u32) -> c_int;
        symbol_name(Module, u32, u32, *const c_char, u32) -> c_int;
        boundary(Module, u64, *const Parameter, u32, *const Boundary) -> u32;
        function(Module, u32, u32, u32, u32) -> c_int;
        global(Module, u32, u64, u32, u32, *const Data, u32, u32) -> c_int;
        body_reserve(Module, u32, *const Counts, *mut Buffers) -> c_int;
        body_commit(Module, u32, *const Counts, u32) -> c_int;
        body_argument_facts(Module, u32, *const ArgumentFact, u32) -> c_int;
        assembly(Module, *const AssemblyView) -> u32;
        validate(Module) -> c_int;
        compile_with_flags(Module, u32, u32, u32) -> c_int;
        object_data(Module) -> *const u8;
        object_size(Module) -> u64;
    }

    struct Context {
        api: Api,
        module: Module,
    }

    impl Context {
        fn new() -> io::Result<Self> {
            let api = Api::load()?;
            // SAFETY: The loaded release function takes no arguments and returns a static string.
            let version = unsafe { (api.version)() };
            // SAFETY: The ABI query has no prerequisites or arguments.
            if unsafe { (api.abi_version)() } != ABI
            || version.is_null()
            // SAFETY: The non-null version string lives as long as the loaded library.
            || unsafe { CStr::from_ptr(version) }.to_bytes() != VERSION
            {
                return Err(io::Error::other("incorrect pinned CPPGM library version"));
            }
            // SAFETY: The negotiated ABI and Linux target are valid module creation arguments.
            let module = unsafe { (api.create)(ABI, 0) };
            if module.is_null() {
                return Err(io::Error::other("cannot create CPPGM Linux x86-64 module"));
            }
            Ok(Self { api, module })
        }

        fn check(&self, ok: bool, action: &str) -> io::Result<()> {
            if ok {
                return Ok(());
            }
            // SAFETY: The live module owns its last diagnostic until the next module call.
            let error = unsafe { (self.api.error)(self.module) };
            let detail = if error.is_null() {
                std::borrow::Cow::Borrowed("unknown error")
            } else {
                // SAFETY: The non-null diagnostic is terminated and copied before any further call.
                unsafe { CStr::from_ptr(error) }.to_string_lossy()
            };
            Err(io::Error::other(format!("CPPGM {action}: {detail}")))
        }
    }

    impl Backend for Context {
        fn symbol(&self, name: &str) -> io::Result<u32> {
            let id =
            // SAFETY: The name bytes remain live for the checked length and are copied by the module.
            unsafe { (self.api.symbol)(self.module, name.as_ptr().cast(), count(name.len())?) };
            self.check(id != NO_ID, "symbol")?;
            Ok(id)
        }

        fn fact(&self, symbol: u32, key: u32, value: u32) -> io::Result<()> {
            self.check(
                // SAFETY: The module is live. Symbol and fact identifiers are validated by CPPGM.
                unsafe { (self.api.symbol_fact)(self.module, symbol, key, value) } != 0,
                "symbol fact",
            )
        }

        fn object_name(&self, symbol: u32, name: &str) -> io::Result<()> {
            // SAFETY: The name points to exactly the supplied number of bytes throughout this call.
            let status = unsafe {
                (self.api.symbol_name)(
                    self.module,
                    symbol,
                    13,
                    name.as_ptr().cast(),
                    count(name.len())?,
                )
            };
            self.check(status != 0, "object symbol")
        }

        fn boundary(
            &self,
            result: u64,
            parameters: &[Parameter],
            boundary: &Boundary,
        ) -> io::Result<u32> {
            // SAFETY: The parameter slice and boundary record are live until the library copies them.
            let id = unsafe {
                (self.api.boundary)(
                    self.module,
                    result,
                    parameters.as_ptr(),
                    count(parameters.len())?,
                    boundary,
                )
            };
            self.check(id != NO_ID, "boundary")?;
            Ok(id)
        }

        fn function(
            &self,
            symbol: u32,
            signature: u32,
            binding: u32,
            defined: bool,
        ) -> io::Result<()> {
            self.check(
                // SAFETY: The live module validates both IDs and copies all scalar arguments.
                unsafe {
                    (self.api.function)(self.module, symbol, signature, binding, defined.into())
                } != 0,
                "function",
            )
        }

        fn global(
            &self,
            symbol: u32,
            ty: u64,
            binding: u32,
            storage: u32,
            data: &[Data],
            imported: bool,
        ) -> io::Result<()> {
            // SAFETY: The module copies the data records synchronously with a checked element count.
            let status = unsafe {
                (self.api.global)(
                    self.module,
                    symbol,
                    ty,
                    binding,
                    storage,
                    data.as_ptr(),
                    count(data.len())?,
                    imported.into(),
                )
            };
            self.check(status != 0, "global")
        }

        fn body(&self, symbol: u32, body: Body) -> io::Result<()> {
            let counts = Counts {
                instructions: count(body.instructions.len())?,
                operands: count(body.operands.len())?,
                literals: count(body.literals.len())?,
                slots: count(body.slots.len())?,
                blocks: count(body.layout.len())?,
            };
            let mut buffers = Buffers::default();
            self.check(
                // SAFETY: The module is live and the counts and writable output record outlive the call.
                unsafe {
                    (self.api.body_reserve)(
                        self.module,
                        symbol,
                        ptr::from_ref(&counts),
                        ptr::from_mut(&mut buffers),
                    )
                } != 0,
                "body reserve",
            )?;
            // The library keeps these buffers live and writable until body_commit.
            // SAFETY: The successful reserve returns disjoint writable arrays for the requested counts.
            unsafe {
                if !body.instructions.is_empty() {
                    buffers.instructions.copy_from_nonoverlapping(
                        body.instructions.as_ptr(),
                        body.instructions.len(),
                    );
                }
                if !body.operands.is_empty() {
                    buffers
                        .operands
                        .copy_from_nonoverlapping(body.operands.as_ptr(), body.operands.len());
                }
                if !body.literals.is_empty() {
                    buffers
                        .literals
                        .copy_from_nonoverlapping(body.literals.as_ptr(), body.literals.len());
                }
                if !body.slots.is_empty() {
                    buffers
                        .slots
                        .copy_from_nonoverlapping(body.slots.as_ptr(), body.slots.len());
                }
                if !body.layout.is_empty() {
                    buffers
                        .layout
                        .copy_from_nonoverlapping(body.layout.as_ptr(), body.layout.len());
                }
            }
            self.check(
                // SAFETY: Each reserved buffer has just been initialized to its corresponding count.
                unsafe {
                    (self.api.body_commit)(self.module, symbol, ptr::from_ref(&counts), body.temps)
                } != 0,
                "body commit",
            )?;
            if !body.facts.is_empty() {
                // SAFETY: The fact slice remains live until its checked number of elements has been copied.
                let status = unsafe {
                    (self.api.body_argument_facts)(
                        self.module,
                        symbol,
                        body.facts.as_ptr(),
                        count(body.facts.len())?,
                    )
                };
                self.check(status != 0, "argument facts")?;
            }
            Ok(())
        }

        fn compile(&mut self, level: u32, layout: SectionLayout) -> io::Result<&[u8]> {
            self.check(
                // SAFETY: The module is live and there is no outstanding buffer reservation.
                unsafe { (self.api.validate)(self.module) } != 0,
                "validation",
            )?;
            let flags = match layout {
                SectionLayout::Combined => 0,
                SectionLayout::PerSymbol => COMPILE_FUNCTION_SECTIONS | COMPILE_DATA_SECTIONS,
            };
            self.check(
                // SAFETY: The validated module is exclusively borrowed. The flags are supported on Linux x86-64.
                unsafe { (self.api.compile_with_flags)(self.module, level, CODE_PIC, flags) } != 0,
                "compilation",
            )?;
            // SAFETY: Successful compilation made the object available on this live module.
            let len = unsafe { (self.api.object_size)(self.module) };
            // SAFETY: The module owns the object and no operation has invalidated it since the size query.
            let data = unsafe { (self.api.object_data)(self.module) };
            let len = usize::try_from(len).map_err(|_| {
                io::Error::other("CPPGM object size exceeds the host address space")
            })?;
            if data.is_null() || len == 0 || len > isize::MAX as usize {
                return Err(io::Error::other("CPPGM returned an invalid object buffer"));
            }
            // The compiled bytes remain owned by the context until it is destroyed.
            // SAFETY: The checked range covers the compiled bytes. The exclusive borrow prevents mutation or destruction.
            Ok(unsafe { slice::from_raw_parts(data, len) })
        }

        fn assembly(&self, assembly: &Assembly<'_>) -> io::Result<u32> {
            let view = AssemblyView {
                dialect: assembly.dialect,
                memory: assembly.memory,
                properties: assembly.properties,
                state_read: assembly.state_read,
                state_write: assembly.state_write,
                argument_count: assembly.arguments,
                location: std::ptr::null(),
                text: assembly.text.as_ptr().cast(),
                operands: assembly.operands.as_ptr(),
                alternatives: assembly.alternatives.as_ptr(),
                groups: assembly.groups.as_ptr(),
                registers: assembly.registers.as_ptr(),
                immediates: std::ptr::null(),
                pieces: assembly.pieces.as_ptr(),
                clobbers: assembly.clobbers.as_ptr(),
                text_size: count(assembly.text.len())?,
                operand_count: count(assembly.operands.len())?,
                alternative_count: count(assembly.alternatives.len())?,
                group_count: count(assembly.groups.len())?,
                register_count: count(assembly.registers.len())?,
                immediate_count: 0,
                piece_count: count(assembly.pieces.len())?,
                clobber_count: count(assembly.clobbers.len())?,
            };
            // SAFETY: All slice pointers in the view are borrowed through this synchronous call.
            let id = unsafe { (self.api.assembly)(self.module, ptr::from_ref(&view)) };
            self.check(id != NO_ID, "assembly template")?;
            Ok(id)
        }
    }
    impl Drop for Context {
        fn drop(&mut self) {
            // SAFETY: A successful create granted unique ownership. The API handle is still loaded.
            unsafe {
                (self.api.destroy)(self.module);
            }
        }
    }

    /// Load the pinned library on the first object request.
    /// # Errors
    /// Returns the loader or module diagnostic if the library cannot be used.
    pub fn open() -> io::Result<Box<dyn Backend>> {
        Ok(Box::new(Context::new()?))
    }
}

#[cfg(bridge_handshake)]
mod handshake {
    //! The foreign boundary of the bridge: the declarations of the pinned CPPGM
    //! `LowIR` library and the only `unsafe` blocks of this crate.
    //!
    //! A [`Module`] owns one library module from creation to destruction. Every
    //! method takes Rust-owned slices and plain numbers; the library copies
    //! names, parameters, initializers and templates, and body records are copied
    //! into the pools it reserves. A failure poisons the library module: read the
    //! message and drop the [`Module`].
    #![expect(
        unsafe_code,
        reason = "the pinned CPPGM LowIR library is a C interface; this module alone calls it"
    )]
    use crate::records::{
        ABI_VERSION, ASM_DIALECT_ATT, ASM_DIALECT_INTEL, ArgumentFact, AsmAlternative, AsmGroup,
        AsmOperand, AsmPiece, AsmRegister, BINDING_DEFAULT, BodyCounts, Boundary, DataItem,
        Instruction, Literal, NO_ID, Parameter, Slot, TARGET_LINUX, Type, Value,
    };
    use std::{
        ffi::{CStr, CString, c_char, c_int, c_void},
        mem::size_of,
        path::Path,
        ptr::{self, NonNull},
    };

    /// `CppgmLowir`: the library's module, opaque to its clients.
    type Opaque = c_void;
    /// `CppgmBodyBuffers`: the pools the library reserves for one body.
    #[repr(C)]
    struct BodyBuffers {
        instructions: *mut Instruction,
        operands: *mut Value,
        literals: *mut Literal,
        slots: *mut Slot,
        layout: *mut u32,
        capacity: BodyCounts,
    }
    /// `CppgmAssembly`: one template as flat arrays with their counts.
    #[repr(C)]
    struct Assembly {
        dialect: u8,
        memory: u8,
        properties: u16,
        state_read: u32,
        state_write: u32,
        argument_count: u32,
        location: *const c_void,
        text: *const c_char,
        operands: *const AsmOperand,
        alternatives: *const AsmAlternative,
        groups: *const AsmGroup,
        registers: *const AsmRegister,
        immediates: *const c_void,
        pieces: *const AsmPiece,
        clobbers: *const AsmRegister,
        text_size: u32,
        operand_count: u32,
        alternative_count: u32,
        group_count: u32,
        register_count: u32,
        immediate_count: u32,
        piece_count: u32,
        clobber_count: u32,
    }
    const _: [(); 64] = [(); size_of::<BodyBuffers>()];
    const _: [(); 120] = [(); size_of::<Assembly>()];

    unsafe extern "C" {
        fn cppgm_lowir_abi_version() -> u32;
        fn cppgm_lowir_version() -> *const c_char;
        fn cppgm_lowir_create(abi_version: u32, target: u32) -> *mut Opaque;
        fn cppgm_lowir_destroy(module: *mut Opaque);
        fn cppgm_lowir_error(module: *const Opaque) -> *const c_char;
        fn cppgm_lowir_symbol(module: *mut Opaque, name: *const c_char, length: u32) -> u32;
        fn cppgm_lowir_boundary(
            module: *mut Opaque,
            result: Type,
            parameters: *const Parameter,
            count: u32,
            boundary: *const Boundary,
        ) -> u32;
        fn cppgm_lowir_function(
            module: *mut Opaque,
            symbol: u32,
            signature: u32,
            binding: u32,
            definition: u32,
        ) -> c_int;
        fn cppgm_lowir_global(
            module: *mut Opaque,
            symbol: u32,
            ty: Type,
            binding: u32,
            storage: u32,
            items: *const DataItem,
            count: u32,
            declaration: u32,
        ) -> c_int;
        fn cppgm_lowir_symbol_fact(module: *mut Opaque, symbol: u32, key: u32, value: u32)
        -> c_int;
        fn cppgm_lowir_body_reserve(
            module: *mut Opaque,
            symbol: u32,
            minimum: *const BodyCounts,
            buffers: *mut BodyBuffers,
        ) -> c_int;
        fn cppgm_lowir_body_commit(
            module: *mut Opaque,
            symbol: u32,
            counts: *const BodyCounts,
            temp_count: u32,
        ) -> c_int;
        fn cppgm_lowir_body_argument_facts(
            module: *mut Opaque,
            symbol: u32,
            facts: *const ArgumentFact,
            count: u32,
        ) -> c_int;
        fn cppgm_lowir_assembly(module: *mut Opaque, assembly: *const Assembly) -> u32;
        fn cppgm_lowir_validate(module: *mut Opaque) -> c_int;
        fn cppgm_lowir_write(module: *mut Opaque, path: *const c_char) -> c_int;
        fn cppgm_lowir_compile(module: *mut Opaque, level: u32, pic: u32) -> c_int;
        fn cppgm_lowir_object_data(module: *const Opaque) -> *const u8;
        fn cppgm_lowir_object_size(module: *const Opaque) -> u64;
    }

    /// What the library reported when it refused a call.
    #[derive(Debug)]
    pub struct Rejected(pub String);

    /// The records of one function body, in the library's pool order.
    pub struct Body<'a> {
        pub instructions: &'a [Instruction],
        pub operands: &'a [Value],
        pub literals: &'a [Literal],
        pub slots: &'a [Slot],
        /// The block identities in layout order.
        pub layout: &'a [u32],
        /// Parameters first, then every defined temporary.
        pub temporaries: u32,
    }
    /// One assembly template with its dialect, memory effect and invocation arity.
    pub struct Template<'a> {
        pub att: bool,
        pub memory: u8,
        pub arguments: u32,
        pub properties: u16,
        pub reads: u32,
        pub writes: u32,
        pub text: &'a [u8],
        pub operands: &'a [AsmOperand],
        pub alternatives: &'a [AsmAlternative],
        pub groups: &'a [AsmGroup],
        pub registers: &'a [AsmRegister],
        pub pieces: &'a [AsmPiece],
        pub clobbers: &'a [AsmRegister],
    }

    fn count(length: usize) -> Result<u32, Rejected> {
        u32::try_from(length)
            .map_err(|_| Rejected("record count exceeds the LowIR library's".into()))
    }

    /// Copy `source` into a pool the library reserved for `capacity` records.
    fn fill<T: Copy>(pool: *mut T, capacity: u32, source: &[T]) -> Result<(), Rejected> {
        if source.is_empty() {
            return Ok(());
        }
        if pool.is_null() || (capacity as usize) < source.len() {
            return Err(Rejected(
                "the LowIR library reserved a smaller body than asked".into(),
            ));
        }
        // SAFETY: `pool` came from a successful `cppgm_lowir_body_reserve` and no
        // library call followed it, so it is valid for `capacity` writes of `T`;
        // the check above bounds `source.len()` by `capacity`. The pool is owned
        // by the library and cannot overlap a Rust slice.
        unsafe { ptr::copy_nonoverlapping(source.as_ptr(), pool, source.len()) };
        Ok(())
    }

    /// One library module and, after compilation, its object.
    pub struct Module {
        raw: NonNull<Opaque>,
        compiled: bool,
    }
    impl Module {
        /// Create a module for x86-64 Linux.
        ///
        /// # Errors
        /// Refuses a library of another interface version or release.
        pub fn create(release: &str) -> Result<Self, Rejected> {
            // SAFETY: the function takes no argument and needs no module.
            let version = unsafe { cppgm_lowir_abi_version() };
            if version != ABI_VERSION {
                return Err(Rejected(format!(
                    "the LowIR library states interface version {version}; this bridge is written for {ABI_VERSION}"
                )));
            }
            // SAFETY: the function takes no argument and needs no module.
            let reported = unsafe { cppgm_lowir_version() };
            if reported.is_null() {
                return Err(Rejected("the LowIR library states no release".into()));
            }
            // SAFETY: the library returns a NUL-terminated string with static
            // storage; it was checked non-null and is copied before any other call.
            let reported = unsafe { CStr::from_ptr(reported) }.to_string_lossy();
            if reported != release {
                return Err(Rejected(format!(
                    "the LowIR library is release {reported}; the backend lock names {release}"
                )));
            }
            // SAFETY: creation takes two numbers and returns null on failure.
            let raw = unsafe { cppgm_lowir_create(ABI_VERSION, TARGET_LINUX) };
            NonNull::new(raw)
                .map(|raw| Self {
                    raw,
                    compiled: false,
                })
                .ok_or_else(|| Rejected("the LowIR library created no module".into()))
        }
        fn failure(&self) -> Rejected {
            // SAFETY: `raw` is the live module this value owns.
            let message = unsafe { cppgm_lowir_error(self.raw.as_ptr()) };
            if message.is_null() {
                return Rejected("the LowIR library failed without a diagnostic".into());
            }
            // SAFETY: the diagnostic is non-null, NUL-terminated and owned by the
            // live module; it is copied here, before any further library call.
            let message = unsafe { CStr::from_ptr(message) }.to_string_lossy();
            Rejected(message.into_owned())
        }
        fn status(&self, status: c_int) -> Result<(), Rejected> {
            if status == 0 {
                Err(self.failure())
            } else {
                Ok(())
            }
        }
        fn identity(&self, id: u32) -> Result<u32, Rejected> {
            if id == NO_ID {
                Err(self.failure())
            } else {
                Ok(id)
            }
        }
        /// Intern a top-level name; the same name gives the same identity.
        ///
        /// # Errors
        /// Reports the library's refusal.
        pub fn symbol(&mut self, name: &str) -> Result<u32, Rejected> {
            let length = count(name.len())?;
            // SAFETY: the pointer and length describe the live `name`; the library
            // copies the bytes and does not need a terminator.
            let id = unsafe { cppgm_lowir_symbol(self.raw.as_ptr(), name.as_ptr().cast(), length) };
            self.identity(id)
        }
        /// Add one signature with its boundary metadata.
        ///
        /// # Errors
        /// Reports the library's refusal.
        pub fn boundary(
            &mut self,
            result: Type,
            parameters: &[Parameter],
            boundary: &Boundary,
        ) -> Result<u32, Rejected> {
            let length = count(parameters.len())?;
            // SAFETY: `parameters` is live for `length` records and `boundary` is
            // a live record; the library copies both.
            let id = unsafe {
                cppgm_lowir_boundary(
                    self.raw.as_ptr(),
                    result,
                    parameters.as_ptr(),
                    length,
                    ptr::from_ref(boundary),
                )
            };
            self.identity(id)
        }
        /// Declare or define a function with the default binding.
        ///
        /// # Errors
        /// Reports the library's refusal.
        pub fn function(
            &mut self,
            symbol: u32,
            signature: u32,
            definition: bool,
        ) -> Result<(), Rejected> {
            // SAFETY: the call takes the live module and plain numbers.
            let status = unsafe {
                cppgm_lowir_function(
                    self.raw.as_ptr(),
                    symbol,
                    signature,
                    BINDING_DEFAULT,
                    u32::from(definition),
                )
            };
            self.status(status)
        }
        /// Declare or define a global with the default binding and a
        /// `STORAGE_*` storage.
        ///
        /// # Errors
        /// Reports the library's refusal.
        pub fn global(
            &mut self,
            symbol: u32,
            ty: Type,
            storage: u32,
            items: &[DataItem],
            declaration: bool,
        ) -> Result<(), Rejected> {
            let length = count(items.len())?;
            // SAFETY: `items` is live for `length` records; the library copies them.
            let status = unsafe {
                cppgm_lowir_global(
                    self.raw.as_ptr(),
                    symbol,
                    ty,
                    BINDING_DEFAULT,
                    storage,
                    items.as_ptr(),
                    length,
                    u32::from(declaration),
                )
            };
            self.status(status)
        }
        /// State one numeric fact of a declared symbol.
        ///
        /// # Errors
        /// Reports the library's refusal.
        pub fn symbol_fact(&mut self, symbol: u32, key: u32, value: u32) -> Result<(), Rejected> {
            // SAFETY: the call takes the live module and plain numbers.
            let status = unsafe { cppgm_lowir_symbol_fact(self.raw.as_ptr(), symbol, key, value) };
            self.status(status)
        }
        /// Reserve the pools of one defined function, fill them and commit.
        ///
        /// # Errors
        /// Reports the library's refusal or a reservation smaller than asked.
        pub fn body(&mut self, symbol: u32, body: &Body<'_>) -> Result<(), Rejected> {
            let counts = BodyCounts {
                instructions: count(body.instructions.len())?,
                operands: count(body.operands.len())?,
                literals: count(body.literals.len())?,
                slots: count(body.slots.len())?,
                blocks: count(body.layout.len())?,
            };
            let mut buffers = BodyBuffers {
                instructions: ptr::null_mut(),
                operands: ptr::null_mut(),
                literals: ptr::null_mut(),
                slots: ptr::null_mut(),
                layout: ptr::null_mut(),
                capacity: BodyCounts::default(),
            };
            // SAFETY: `counts` and `buffers` are live locals of the stated record
            // types; the library reads the first and fills the second.
            let status = unsafe {
                cppgm_lowir_body_reserve(
                    self.raw.as_ptr(),
                    symbol,
                    ptr::from_ref(&counts),
                    ptr::from_mut(&mut buffers),
                )
            };
            self.status(status)?;
            let capacity = buffers.capacity;
            fill(
                buffers.instructions,
                capacity.instructions,
                body.instructions,
            )?;
            fill(buffers.operands, capacity.operands, body.operands)?;
            fill(buffers.literals, capacity.literals, body.literals)?;
            fill(buffers.slots, capacity.slots, body.slots)?;
            fill(buffers.layout, capacity.blocks, body.layout)?;
            // SAFETY: `counts` is a live record naming exactly the records written
            // above into the pools this module reserved for `symbol`.
            let status = unsafe {
                cppgm_lowir_body_commit(
                    self.raw.as_ptr(),
                    symbol,
                    ptr::from_ref(&counts),
                    body.temporaries,
                )
            };
            self.status(status)
        }
        /// State the classes of call arguments of a committed body.
        ///
        /// # Errors
        /// Reports the library's refusal.
        pub fn argument_facts(
            &mut self,
            symbol: u32,
            facts: &[ArgumentFact],
        ) -> Result<(), Rejected> {
            let length = count(facts.len())?;
            // SAFETY: `facts` is live for `length` records; the library copies them.
            let status = unsafe {
                cppgm_lowir_body_argument_facts(self.raw.as_ptr(), symbol, facts.as_ptr(), length)
            };
            self.status(status)
        }
        /// Define one assembly template and return its identity.
        ///
        /// # Errors
        /// Reports the library's refusal.
        pub fn assembly(&mut self, template: &Template<'_>) -> Result<u32, Rejected> {
            let record = Assembly {
                dialect: if template.att {
                    ASM_DIALECT_ATT
                } else {
                    ASM_DIALECT_INTEL
                },
                memory: template.memory,
                properties: template.properties,
                state_read: template.reads,
                state_write: template.writes,
                argument_count: template.arguments,
                location: ptr::null(),
                text: template.text.as_ptr().cast(),
                operands: template.operands.as_ptr(),
                alternatives: template.alternatives.as_ptr(),
                groups: template.groups.as_ptr(),
                registers: template.registers.as_ptr(),
                immediates: ptr::null(),
                pieces: template.pieces.as_ptr(),
                clobbers: template.clobbers.as_ptr(),
                text_size: count(template.text.len())?,
                operand_count: count(template.operands.len())?,
                alternative_count: count(template.alternatives.len())?,
                group_count: count(template.groups.len())?,
                register_count: count(template.registers.len())?,
                immediate_count: 0,
                piece_count: count(template.pieces.len())?,
                clobber_count: count(template.clobbers.len())?,
            };
            // SAFETY: `record` is a live record whose every array pointer names a
            // live slice of `template` with exactly the count stated beside it;
            // the absent arrays are null with a zero count. The library copies all.
            let id = unsafe { cppgm_lowir_assembly(self.raw.as_ptr(), ptr::from_ref(&record)) };
            self.identity(id)
        }
        /// Validate the constructed module.
        ///
        /// # Errors
        /// Reports the library's diagnostic.
        pub fn validate(&mut self) -> Result<(), Rejected> {
            // SAFETY: the call takes only the live module.
            let status = unsafe { cppgm_lowir_validate(self.raw.as_ptr()) };
            self.status(status)
        }
        /// Write the library's own text view of the module to `path`.
        ///
        /// # Errors
        /// Reports an unrepresentable path or the library's refusal.
        pub fn write(&mut self, path: &Path) -> Result<(), Rejected> {
            let path = CString::new(path.as_os_str().as_encoded_bytes())
                .map_err(|_| Rejected("the LowIR view path holds a NUL byte".into()))?;
            // SAFETY: `path` is a live NUL-terminated string for the whole call.
            let status = unsafe { cppgm_lowir_write(self.raw.as_ptr(), path.as_ptr()) };
            self.status(status)
        }
        /// Compile the module once into a relocatable object.
        ///
        /// # Errors
        /// Reports the library's diagnostic.
        pub fn compile(&mut self, level: u32, pic: bool) -> Result<(), Rejected> {
            // SAFETY: the call takes the live module and plain numbers.
            let status = unsafe { cppgm_lowir_compile(self.raw.as_ptr(), level, u32::from(pic)) };
            self.status(status)?;
            self.compiled = true;
            Ok(())
        }
        /// The bytes of the compiled object, owned by the module.
        ///
        /// # Errors
        /// Reports a module that was not compiled or that holds no object.
        pub fn object(&self) -> Result<&[u8], Rejected> {
            if !self.compiled {
                return Err(Rejected("the LowIR module was not compiled".into()));
            }
            // SAFETY: the call only reads the live module.
            let data = unsafe { cppgm_lowir_object_data(self.raw.as_ptr()) };
            // SAFETY: the call only reads the live module.
            let size = unsafe { cppgm_lowir_object_size(self.raw.as_ptr()) };
            let size = usize::try_from(size)
                .map_err(|_| Rejected("the LowIR object exceeds the address space".into()))?;
            if data.is_null() || size == 0 {
                return Err(Rejected("the LowIR library made an empty object".into()));
            }
            // SAFETY: after a successful compilation the library keeps `size`
            // initialized bytes at `data` until the module is destroyed. Only
            // `drop` destroys it and compilation is allowed once, so the buffer
            // outlives the shared borrow of `self` this slice carries.
            Ok(unsafe { std::slice::from_raw_parts(data, size) })
        }
    }
    impl Drop for Module {
        fn drop(&mut self) {
            // SAFETY: `raw` is the module this value created and owns; it is
            // destroyed exactly once, here.
            unsafe { cppgm_lowir_destroy(self.raw.as_ptr()) };
        }
    }
}
