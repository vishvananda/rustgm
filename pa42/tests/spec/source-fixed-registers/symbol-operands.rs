#[cfg(not(older_profile))]
#[unsafe(no_mangle)]
pub extern "C" fn rg_source_asm_target() {}

#[cfg(not(older_profile))]
#[lang = "sync"]
pub unsafe auto trait Sync {}

#[cfg(rustc_oracle)]
#[lang = "drop_glue"]
pub unsafe fn drop_glue<T: PointeeSized>(_: &mut T) {}

#[cfg(not(older_profile))]
pub static ASSEMBLY_VALUE: u32 = 42;

#[cfg(not(older_profile))]
pub fn templated_symbol<T>() -> u64 {
    let address: u64;
    unsafe {
        asm!(
            "lea {0}, [rip + {target}]",
            out(reg) address,
            target = sym rg_source_asm_target,
            options(nomem, nostack),
        );
    }
    address
}

#[cfg(not(older_profile))]
pub fn static_value<T>() -> u32 {
    let value: u32;
    unsafe {
        asm!(
            "mov {0:e}, dword ptr [rip + {target}]",
            out(reg) value,
            target = sym ASSEMBLY_VALUE,
            options(readonly, nostack),
        );
    }
    value
}
