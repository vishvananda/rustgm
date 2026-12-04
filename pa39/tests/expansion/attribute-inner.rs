//! An inner attribute macro is unstable in rustc.
mod inner {
    #![probe::stamp(inner)]
}
