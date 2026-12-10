#![no_std]
#![no_main]

use core::fmt::{self, Write};

#[link(name = "c")]
unsafe extern "C" {
    fn write(fd: i32, buf: *const u8, count: usize) -> isize;
    fn abort() -> !;
}

struct Out {
    buf: [u8; 256],
    len: usize,
}

impl Out {
    fn flush(&mut self) {
        let mut done = 0;
        while done < self.len {
            let n = unsafe { write(1, self.buf.as_ptr().add(done), self.len - done) };
            if n <= 0 {
                unsafe { abort() }
            }
            done += n as usize;
        }
        self.len = 0;
    }
}

impl Write for Out {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for &b in s.as_bytes() {
            if self.len == self.buf.len() {
                self.flush();
            }
            self.buf[self.len] = b;
            self.len += 1;
        }
        Ok(())
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    unsafe { abort() }
}

#[unsafe(no_mangle)]
pub extern "C" fn main(_argc: i32, _argv: *const *const u8) -> i32 {
    let mut out = Out {
        buf: [0; 256],
        len: 0,
    };
    let status = match run(&mut out) {
        Ok(()) => 0,
        Err(fmt::Error) => 1,
    };
    out.flush();
    status
}

fn check_int<T: itoa::Integer + fmt::Display + Copy>(
    out: &mut Out,
    buf: &mut itoa::Buffer,
    label: &str,
    values: &[T],
) -> fmt::Result {
    write!(out, "{label}:")?;
    for &value in values {
        let formatted = buf.format(value);
        write!(out, " {formatted}")?;
    }
    writeln!(out)
}

fn run(out: &mut Out) -> fmt::Result {
    let mut buf = itoa::Buffer::new();
    check_int(
        out,
        &mut buf,
        "i8",
        &[i8::MIN, -100, -10, -1, 0, 1, 9, 10, 99, i8::MAX],
    )?;
    check_int(out, &mut buf, "u8", &[0, 1, 9, 10, 99, 100, 254, u8::MAX])?;
    check_int(
        out,
        &mut buf,
        "i16",
        &[i16::MIN, -10000, -999, -1, 0, 1, 999, 10000, i16::MAX],
    )?;
    check_int(
        out,
        &mut buf,
        "u16",
        &[0, 1, 999, 1000, 9999, 10000, 65534, u16::MAX],
    )?;
    check_int(
        out,
        &mut buf,
        "i32",
        &[
            i32::MIN,
            -1_000_000_000,
            -9999,
            -1,
            0,
            1,
            9999,
            1_000_000_000,
            i32::MAX,
        ],
    )?;
    check_int(
        out,
        &mut buf,
        "u32",
        &[
            0,
            1,
            9999,
            10_000,
            99_999_999,
            100_000_000,
            u32::MAX - 1,
            u32::MAX,
        ],
    )?;
    check_int(
        out,
        &mut buf,
        "i64",
        &[
            i64::MIN,
            -9_223_372_036_854_775_807,
            -10_000_000_000_000_000,
            -1,
            0,
            1,
            10_000_000_000_000_000,
            i64::MAX,
        ],
    )?;
    check_int(
        out,
        &mut buf,
        "u64",
        &[
            0,
            1,
            999_999_999_999_999_999,
            1_000_000_000_000_000_000,
            u64::MAX - 1,
            u64::MAX,
        ],
    )?;
    check_int(
        out,
        &mut buf,
        "i128",
        &[
            i128::MIN,
            -100_000_000_000_000_000_000_000_000_000_000_000_000,
            -1,
            0,
            1,
            100_000_000_000_000_000_000_000_000_000_000_000_000,
            i128::MAX,
        ],
    )?;
    check_int(
        out,
        &mut buf,
        "u128",
        &[
            0,
            1,
            999_999_999_999_999_999_999_999_999_999_999_999_999,
            u128::MAX - 1,
            u128::MAX,
        ],
    )?;
    check_int(
        out,
        &mut buf,
        "isize",
        &[isize::MIN, -42, 0, 42, isize::MAX],
    )?;
    check_int(out, &mut buf, "usize", &[0, 7, 1024, usize::MAX])?;

    // Powers of 10 and 2 reused through one cloned buffer.
    let mut cloned = buf.clone();
    let mut p10 = 1_u64;
    write!(out, "pow10:")?;
    for _ in 0..19 {
        write!(out, " {}", cloned.format(p10))?;
        p10 = p10.saturating_mul(10);
    }
    writeln!(out)?;

    let mut p2 = 1_u128;
    let mut total_len = 0_usize;
    for shift in 0..=127_u32 {
        let s = buf.format(p2 << shift);
        total_len += s.len();
    }
    writeln!(out, "pow2_total_digits: {total_len}")?;
    Ok(())
}
