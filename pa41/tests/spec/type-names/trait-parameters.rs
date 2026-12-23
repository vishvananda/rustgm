#![warn(non_camel_case_types)]

trait Convert<input> {
    type output;
    fn map<result>(value: input) -> result;
}
