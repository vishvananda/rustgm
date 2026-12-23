fn build() {
    #[cfg(reject)]
    dependency::refuse!();
    #[cfg(unresolved)]
    dependency::dispatch!();
    #[cfg(forward)]
    dependency::forward!(unknown!());
    #[cfg(missing)]
    let _ = format_args!("{} {}", 1);
    #[cfg(escaped)]
    let _ = format_args!("\u{03bb} {{}} {} {}", 1);
    #[cfg(raw)]
    let _ = format_args!(r#"{{}} {} {}"#, 1);
    #[cfg(numbered)]
    let _ = format_args!("\u{03bb} {0} {7}", 1);
    #[cfg(raw_index)]
    let _ = format_args!(r#"{0} {2}"#, 1);
    #[cfg(width)]
    let _ = format_args!("{:3$}", 1);
    #[cfg(precision)]
    let _ = format_args!("{:0$.5$}", 1);
    #[cfg(specifier)]
    let _ = format_args!("{:q}", 1);
    #[cfg(closing)]
    let _ = format_args!("a}b", 1);
    #[cfg(unused_argument)]
    let _ = format_args!("{}", 1, value = 2);
}
