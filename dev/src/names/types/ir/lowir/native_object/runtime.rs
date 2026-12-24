use crate::fasthash::HashMap;
use std::io;

use super::super::model::{Procedure, Program, Symbol, Ty};
use super::sink::{BodySpec, Context};
use super::{ObjectWriter, abi, scalar};

const MARKER: &str = "__rust_no_alloc_shim_is_unstable_v2";
const ALLOC_ERROR: &str = "__rust_alloc_error_handler";
const DEFAULT_ALLOC_ERROR: &str = "__rdl_alloc_error_handler";

#[derive(Default)]
pub(super) struct Runtime {
    enabled: bool,
    weak: bool,
    functions: HashMap<Box<str>, RuntimeFunction>,
}

struct RuntimeFunction {
    symbol: u32,
    signature: u32,
    parameters: Box<[Ty]>,
    result: Ty,
    never: bool,
    variadic: bool,
    defined: bool,
}

impl Runtime {
    pub(super) fn select(&mut self, program: &Program) {
        if program.linkage.joined || program.linkage.alloc_runtime || program.weak_globals.is_some()
        {
            self.enabled = true;
            self.weak |= !program.linkage.joined;
        }
    }

    pub(super) fn record(
        &mut self,
        program: &Program,
        procedure: &Procedure,
        symbol: u32,
        signature: u32,
        defined: bool,
    ) {
        let Symbol::Rust(def) = procedure.symbol else {
            return;
        };
        let Some(name) = program.native_procedure_name(def) else {
            return;
        };
        if !(name.starts_with("__rdl_") || name.starts_with("__rust_")) {
            return;
        }
        let ty = &program.signatures[procedure.signature.index()];
        if self.functions.get(name).is_none_or(|old| !old.defined) {
            self.functions.insert(
                name.into(),
                RuntimeFunction {
                    symbol,
                    signature,
                    parameters: program.params(ty).into(),
                    result: ty.result,
                    never: ty.never,
                    variadic: ty.variadic,
                    defined,
                },
            );
        }
    }
}

impl ObjectWriter {
    /// A separately compiled sysroot cannot see the final program's
    /// global allocator. Let a strong definition there override the shim.
    pub(crate) fn allow_allocator_override(&mut self) {
        self.runtime.weak = true;
    }

    pub(super) fn write_runtime(&mut self) -> io::Result<()> {
        use Ty::{I64, Ptr, Void};
        if !self.runtime.enabled {
            return Ok(());
        }
        let functions = &self.runtime.functions;
        let binding = if self.runtime.weak { 3 } else { 0 };
        if functions
            .get("__rdl_alloc")
            .is_some_and(|func| func.defined)
        {
            let allocators: &[(&str, &[Ty], Ty, u32)] = &[
                ("alloc", &[I64, Ptr], Ptr, 1),
                ("alloc_zeroed", &[I64, Ptr], Ptr, 1),
                ("dealloc", &[Ptr, I64, Ptr], Void, 2),
                ("realloc", &[Ptr, I64, Ptr, I64], Ptr, 2),
            ];
            for &(operation, params, result, alignment) in allocators {
                let hook_name = format!("__rust_{operation}");
                let Some(hook) = functions
                    .get(hook_name.as_str())
                    .filter(|func| !func.defined)
                else {
                    continue;
                };
                let default_name = format!("__rdl_{operation}");
                let Some(fallback) = functions
                    .get(default_name.as_str())
                    .filter(|func| func.defined)
                else {
                    continue;
                };
                let indirect = hook.require(&hook_name, params, result, false).is_ok();
                let mut default_params = params.to_vec();
                default_params[alignment as usize] = I64;
                if !indirect {
                    hook.require(&hook_name, &default_params, result, false)?;
                }
                fallback.require(&default_name, &default_params, result, false)?;
                let body = wrapper(hook, Some(fallback.symbol), indirect.then_some(alignment))?;
                self.context.define_runtime(hook, binding, body)?;
                self.definitions.insert(hook.symbol);
            }
            if let Some(marker) = functions.get(MARKER).filter(|func| !func.defined) {
                marker.require(MARKER, &[], Void, false)?;
                self.context
                    .define_runtime(marker, binding, wrapper(marker, None, None)?)?;
                self.definitions.insert(marker.symbol);
            }
        }
        if let Some(hook) = functions.get(ALLOC_ERROR).filter(|func| !func.defined)
            && let Some(fallback) = functions
                .get(DEFAULT_ALLOC_ERROR)
                .filter(|func| func.defined)
        {
            hook.require(ALLOC_ERROR, &[I64, I64], Void, true)?;
            fallback.require(DEFAULT_ALLOC_ERROR, &[I64, I64], Void, true)?;
            self.context.define_runtime(
                hook,
                binding,
                wrapper(hook, Some(fallback.symbol), None)?,
            )?;
            self.definitions.insert(hook.symbol);
        }
        Ok(())
    }
}

impl RuntimeFunction {
    fn require(&self, name: &str, params: &[Ty], result: Ty, never: bool) -> io::Result<()> {
        if *self.parameters != *params
            || self.result != result
            || self.never != never
            || self.variadic
        {
            return Err(io::Error::other(format!(
                "incompatible Rust allocator signature for {name}"
            )));
        }
        Ok(())
    }
}

impl Context {
    fn define_runtime(
        &mut self,
        hook: &RuntimeFunction,
        binding: u32,
        body: BodySpec,
    ) -> io::Result<()> {
        self.function(hook.symbol, hook.signature, binding, true)?;
        if binding == 3 {
            self.fact(hook.symbol, 21, 1)?;
        }
        self.body(hook.symbol, body)
    }
}

fn wrapper(
    hook: &RuntimeFunction,
    fallback: Option<u32>,
    alignment: Option<u32>,
) -> io::Result<BodySpec> {
    let mut body = BodySpec::default();
    body.layout.push(0);
    body.temps = abi::count(hook.parameters.len())?;
    let result_type = scalar(hook.result);
    let mut end = abi::instruction(if hook.never { 47 } else { 46 }, result_type);
    if let Some(fallback) = fallback {
        body.operands
            .extend((0..body.temps).map(|index| abi::value(1, index)));
        if let Some(index) = alignment {
            // The Rust ABI passes Alignment indirectly. The std defaults
            // receive the underlying alignment word.
            let mut load = abi::instruction(4, scalar(Ty::I64));
            load.ops[0] = abi::value(1, index);
            load.result = body.temps;
            body.temps += 1;
            body.operands[index as usize] = abi::value(1, load.result);
            body.instructions.push(load);
        }
        let mut call = abi::instruction(21, result_type);
        call.ops[0] = abi::value(3, fallback);
        call.extra_count = abi::count(body.operands.len())?;
        if hook.result != Ty::Void {
            call.result = body.temps;
            body.temps += 1;
            end.ops[0] = abi::value(1, call.result);
        }
        body.instructions.push(call);
    }
    body.instructions.push(end);
    Ok(body)
}
