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
}
