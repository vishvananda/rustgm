mod codec;
mod hosts;
mod interface;
mod print;
mod process;
// Share wire constants with the proc-macro server.
#[allow(dead_code)]
#[path = "../../src/expand/procedural/protocol.rs"]
mod protocol;
mod tokens;

pub(crate) use codec::{Delimiter, Group, Literal, Node, Reader, Tree, Writer, invalid};
pub(crate) use hosts::{EntryKey, Hosts};
pub(crate) use print::print;
pub(crate) use protocol::{MAX_DEPTH, call, spacing};
pub(crate) use tokens::{TokenReader, read_tokens};

use crate::fasthash::HashMap;
use std::ffi::{OsStr, OsString};
use std::path::PathBuf;
use std::time::Duration;

use super::Mode;
use crate::driver::Failure;
use crate::names;

pub(super) use interface::write_interface;

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
#[repr(u8)]
pub(crate) enum Kind {
    Bang = 0,
    Attribute = 1,
    Derive = 2,
}

impl Kind {
    pub(crate) fn attribute(name: &str) -> Option<Self> {
        match name {
            "proc_macro" => Some(Self::Bang),
            "proc_macro_attribute" => Some(Self::Attribute),
            "proc_macro_derive" => Some(Self::Derive),
            _ => None,
        }
    }
}

#[derive(Default)]
pub(super) struct Options {
    pub(super) crate_name: Option<String>,
    pub(super) identity: Option<String>,
    pub(super) interface_output: Option<PathBuf>,
    pub(super) harness_output: Option<PathBuf>,
    pub(super) selected: Selection,
    pub(super) timeout: Option<Duration>,
}

#[derive(Default)]
pub(super) struct Selection {
    interfaces: HashMap<String, PathBuf>,
    hosts: HashMap<String, PathBuf>,
}

impl Selection {
    pub(super) fn insert(&mut self, interface: bool, arg: &OsStr) -> Result<(), Failure> {
        let (name, path) = split_path(arg)?;
        let entries = if interface {
            &mut self.interfaces
        } else {
            &mut self.hosts
        };
        if entries.insert(name, path).is_some() {
            return Err(Failure::Usage("repeated procedural macro crate selection"));
        }
        Ok(())
    }

    pub(super) fn is_empty(&self) -> bool {
        self.interfaces.is_empty() && self.hosts.is_empty()
    }

    pub(super) fn validate(&self) -> Result<(), Failure> {
        if self.interfaces.len() != self.hosts.len()
            || self
                .interfaces
                .keys()
                .any(|name| !self.hosts.contains_key(name))
        {
            return Err(Failure::Usage(
                "procedural macro crates require both an interface and a host",
            ));
        }
        Ok(())
    }
}

impl Options {
    pub(super) fn parse(
        &mut self,
        option: &[u8],
        args: &mut impl Iterator<Item = OsString>,
    ) -> Result<bool, Failure> {
        match option {
            b"--proc-macro-crate" => {
                let name = read_text(args, "expected a procedural macro crate name")?;
                if names::LibraryIdentity::new(&name, "source").is_none() {
                    return Err(Failure::Usage("invalid procedural macro crate name"));
                }
                set_once(&mut self.crate_name, name)?;
            }
            b"--proc-macro-identity" => {
                let identity = read_text(args, "expected a procedural macro host identity")?;
                if identity.contains('\0') {
                    return Err(Failure::Usage("invalid procedural macro host identity"));
                }
                set_once(&mut self.identity, identity)?;
            }
            b"--proc-macro-interface-output" | b"--proc-macro-harness-output" => {
                let path = args
                    .next()
                    .filter(|path| !path.is_empty())
                    .ok_or(Failure::Usage("expected a procedural macro output path"))?;
                let output = if option == b"--proc-macro-interface-output" {
                    &mut self.interface_output
                } else {
                    &mut self.harness_output
                };
                set_once(output, path.into())?;
            }
            b"--proc-macro-extern" | b"--proc-macro-host" => {
                let arg = args
                    .next()
                    .ok_or(Failure::Usage("expected NAME=PATH for procedural macro"))?;
                self.selected
                    .insert(option == b"--proc-macro-extern", &arg)?;
            }
            b"--proc-macro-timeout" => {
                let value = read_text(args, "expected a procedural macro timeout in seconds")?;
                let seconds = value
                    .parse::<u32>()
                    .ok()
                    .filter(|&value| value != 0)
                    .ok_or(Failure::Usage(
                        "expected a positive procedural macro timeout in seconds",
                    ))?;
                set_once(&mut self.timeout, Duration::from_secs(seconds.into()))?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    pub(super) fn interface(&self, mode: &Mode) -> Result<bool, Failure> {
        self.selected.validate()?;
        let output = self.interface_output.is_some()
            || self.harness_output.is_some()
            || self.identity.is_some();
        if output
            && !(matches!(mode, Mode::ExpandedCrate(_))
                && self.crate_name.is_some()
                && self.identity.is_some()
                && self.interface_output.is_some()
                && self.harness_output.is_some()
                && self.interface_output != self.harness_output)
        {
            return Err(Failure::Usage(
                "procedural macro interface requires an expanded crate, identity and both output paths",
            ));
        }
        Ok(output)
    }
}

fn read_text(
    args: &mut impl Iterator<Item = OsString>,
    error: &'static str,
) -> Result<String, Failure> {
    args.next()
        .and_then(|arg| arg.into_string().ok())
        .filter(|arg| !arg.is_empty())
        .ok_or(Failure::Usage(error))
}

fn set_once<T>(slot: &mut Option<T>, value: T) -> Result<(), Failure> {
    if slot.replace(value).is_some() {
        Err(Failure::Usage("repeated procedural macro option"))
    } else {
        Ok(())
    }
}

fn split_path(argument: &OsStr) -> Result<(String, PathBuf), Failure> {
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    let error = Failure::Usage("expected a procedural macro crate name and path");
    let bytes = argument.as_bytes();
    let Some(separator) = bytes.iter().position(|&byte| byte == b'=') else {
        return Err(error);
    };
    let (name, path) = (&bytes[..separator], &bytes[separator + 1..]);
    let name = std::str::from_utf8(name)
        .map_err(|_| Failure::Usage("invalid procedural macro crate name"))?;
    if names::LibraryIdentity::new(name, "source").is_none() || path.is_empty() {
        return Err(error);
    }
    Ok((name.to_owned(), OsString::from_vec(path.to_vec()).into()))
}
