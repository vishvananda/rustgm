use crate::fasthash::HashMap;
use std::ffi::OsString;
use std::io;
use std::os::unix::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::interface::MAGIC;
use super::process::{Process, describe_io};
use super::{
    Kind, Reader, Selection, Tree, Writer,
    protocol::{self, notify, tag},
};
use crate::procedural::{Callbacks, EntryKey, invalid};
use crate::source::Span;

struct Entry {
    span: Span,
    kind: Kind,
    helpers: Box<[Box<str>]>,
}

struct Host {
    identity: String,
    source: PathBuf,
    edition: crate::edition::Edition,
    executable: PathBuf,
    entries: Vec<Entry>,
    exports: HashMap<String, [Option<u32>; 3]>,
    process: Option<Process>,
}

pub(crate) struct Hosts {
    paths: HashMap<String, u32>,
    providers: Vec<Host>,
    timeout: Duration,
    environment: HashMap<String, String>,
}

impl Hosts {
    pub(in crate::driver) fn load(
        selection: &Selection,
        timeout: Option<Duration>,
        environment: Option<&HashMap<String, String>>,
    ) -> io::Result<Option<Box<Self>>> {
        if selection.is_empty() {
            return Ok(None);
        }
        let mut hosts = Self {
            providers: Vec::new(),
            paths: HashMap::with_capacity_and_hasher(
                selection.interfaces.len(),
                crate::fasthash::Build,
            ),
            timeout: timeout.unwrap_or(Duration::from_secs(120)),
            environment: environment.cloned().unwrap_or_default(),
        };
        let mut interfaces: Vec<_> = selection.interfaces.iter().collect();
        interfaces.sort_unstable_by_key(|&(name, _)| name);
        let mut builds = HashMap::default();
        for (name, interface) in interfaces {
            let files = (
                std::path::absolute(interface)?,
                std::path::absolute(&selection.hosts[name])?,
            );
            let index = match builds.entry(files) {
                std::collections::hash_map::Entry::Occupied(build) => *build.get(),
                std::collections::hash_map::Entry::Vacant(build) => {
                    let (interface, executable) = build.key();
                    let data = std::fs::read(interface)?;
                    let index = u32::try_from(hosts.providers.len())
                        .map_err(|_| invalid("too many procedural macro hosts"))?;
                    hosts
                        .providers
                        .push(Host::decode(&data, executable.clone())?);
                    *build.insert(index)
                }
            };
            hosts.paths.insert(name.clone(), index);
        }
        for (interface, executable) in &selection.dependencies {
            let files = (
                std::path::absolute(interface)?,
                std::path::absolute(executable)?,
            );
            if let std::collections::hash_map::Entry::Vacant(build) = builds.entry(files) {
                let (interface, executable) = build.key();
                let data = std::fs::read(interface)?;
                let index = u32::try_from(hosts.providers.len())
                    .map_err(|_| invalid("too many procedural macro hosts"))?;
                hosts
                    .providers
                    .push(Host::decode(&data, executable.clone())?);
                build.insert(index);
            }
        }
        Ok(Some(Box::new(hosts)))
    }
}

impl crate::procedural::Hosts for Hosts {
    fn has_item_macros(&self) -> bool {
        self.providers
            .iter()
            .any(|host| host.entries.iter().any(|entry| entry.kind != Kind::Bang))
    }

    fn contains(&self, name: &str) -> bool {
        self.paths.contains_key(name)
    }

    fn crate_names(&self) -> Vec<&str> {
        let mut names: Vec<_> = self.paths.keys().map(String::as_str).collect();
        names.sort_unstable();
        names
    }

    fn exports(&self, name: &str) -> Option<Vec<(&str, Kind, EntryKey)>> {
        let &host = self.paths.get(name)?;
        let mut entries: Vec<_> = self.providers[host as usize]
            .exports
            .iter()
            .flat_map(|(name, entries)| {
                entries.iter().flatten().map(move |&entry| {
                    (
                        name.as_str(),
                        self.providers[host as usize].entries[entry as usize].kind,
                        EntryKey(host, entry),
                    )
                })
            })
            .collect();
        entries.sort_unstable_by_key(|&(_, _, key)| key.1);
        Some(entries)
    }

    fn entry(&self, krate: &str, name: &str, kind: Kind) -> Option<EntryKey> {
        let &index = self.paths.get(krate)?;
        let entry = self.providers[index as usize].exports.get(name)?[kind as usize]?;
        Some(EntryKey(index, entry))
    }

    fn identity(&self, krate: &str) -> Option<&str> {
        let &index = self.paths.get(krate)?;
        Some(&self.providers[index as usize].identity)
    }

    fn identity_entry(&self, identity: &str, name: &str, kind: Kind) -> Option<EntryKey> {
        self.providers
            .iter()
            .zip(0..)
            .filter(|(host, _)| host.identity == identity)
            .find_map(|(host, index)| {
                let entry = host.exports.get(name)?[kind as usize]?;
                Some(EntryKey(index, entry))
            })
    }

    fn definition(&self, key: EntryKey) -> (&Path, Span, crate::edition::Edition) {
        let host = &self.providers[key.0 as usize];
        (
            &host.source,
            host.entries[key.1 as usize].span,
            host.edition,
        )
    }

    fn helpers(&self, key: EntryKey) -> &[Box<str>] {
        &self.providers[key.0 as usize].entries[key.1 as usize].helpers
    }

    fn expand(
        &mut self,
        entry: EntryKey,
        spans: [u32; 3],
        input: &[Tree],
        attribute: Option<&[Tree]>,
        callbacks: &mut dyn Callbacks,
    ) -> Result<Vec<Tree>, String> {
        let host = &mut self.providers[entry.0 as usize];
        let deadline = Instant::now() + self.timeout;
        let process = if let Some(process) = &mut host.process {
            process
        } else {
            let process = host.start(&self.environment, deadline)?;
            host.process.insert(process)
        };
        let mut request = Writer::new(tag::EXPAND);
        request.word(entry.1);
        let kind = host.entries[entry.1 as usize].kind;
        debug_assert_eq!(kind == Kind::Attribute, attribute.is_some());
        request.byte(kind as u8);
        for span in spans {
            request.word(span);
        }
        request.stream(input);
        if let Some(arguments) = attribute {
            request.stream(arguments);
        }
        process.send(request, deadline)?;
        let mut errors = Vec::new();
        loop {
            let mut frame = process.receive(deadline)?;
            match frame.byte().map_err(|error| describe_io(&error))? {
                tag::CALL => {
                    let method = frame.byte().map_err(|error| describe_io(&error))?;
                    let mut reply = Writer::new(tag::REPLY);
                    callbacks
                        .callback(method, &mut frame, &mut reply, &mut errors)
                        .map_err(|error| describe_io(&error))?;
                    frame.end().map_err(|error| describe_io(&error))?;
                    process.send(reply, deadline)?;
                }
                tag::NOTIFY => {
                    notification(&mut frame, &mut errors).map_err(|error| describe_io(&error))?;
                    frame.end().map_err(|error| describe_io(&error))?;
                }
                tag::PANIC => {
                    return Err(panic_message(&mut frame).map_err(|error| describe_io(&error))?);
                }
                tag::RESULT => {
                    if frame.flag().map_err(|error| describe_io(&error))? {
                        return Err(panic_message(&mut frame).map_err(|error| describe_io(&error))?);
                    }
                    let output = frame.stream().map_err(|error| describe_io(&error))?;
                    frame.end().map_err(|error| describe_io(&error))?;
                    return if errors.is_empty() {
                        Ok(output)
                    } else {
                        Err(errors.join("\n"))
                    };
                }
                _ => return Err("unexpected frame from procedural macro host".into()),
            }
        }
    }
}

impl Drop for Hosts {
    fn drop(&mut self) {
        for host in &mut self.providers {
            if let Some(process) = &mut host.process {
                process.shutdown();
            }
        }
    }
}

impl Host {
    fn decode(data: &[u8], executable: PathBuf) -> io::Result<Self> {
        let data = data
            .strip_prefix(MAGIC)
            .ok_or_else(|| invalid("invalid procedural macro interface version"))?;
        let mut reader = Reader::new(data);
        let identity = reader.text()?.to_owned();
        let _name = reader.text()?;
        let source = OsString::from_vec(reader.bytes()?.to_vec()).into();
        let edition = crate::edition::Edition::from_wire(reader.byte()?)
            .ok_or_else(|| invalid("invalid procedural macro edition"))?;
        let count = reader.word()?;
        let mut entries = Vec::new();
        let mut exports = HashMap::<String, [Option<u32>; 3]>::default();
        for index in 0..count {
            let kind = match reader.byte()? {
                0 => Kind::Bang,
                1 => Kind::Attribute,
                2 => Kind::Derive,
                _ => return Err(invalid("invalid procedural macro entry kind")),
            };
            let name = reader.text()?;
            let start = reader.word()?;
            let end = reader.word()?;
            if start > end
                || name.is_empty()
                || exports.entry(name.to_owned()).or_default()[kind as usize]
                    .replace(index)
                    .is_some()
            {
                return Err(invalid("invalid procedural macro entry"));
            }
            let mut helpers = Vec::new();
            for _ in 0..reader.word()? {
                helpers.push(Box::from(reader.text()?));
            }
            entries.push(Entry {
                span: Span { start, end },
                kind,
                helpers: helpers.into_boxed_slice(),
            });
        }
        reader.end()?;
        Ok(Self {
            identity,
            source,
            edition,
            executable,
            entries,
            exports,
            process: None,
        })
    }

    fn start(
        &self,
        environment: &HashMap<String, String>,
        deadline: Instant,
    ) -> Result<Process, String> {
        let mut process = Process::start(&self.executable, environment, deadline)?;
        let mut hello = process.receive(deadline)?;
        let expected = hello.byte().map_err(|error| describe_io(&error))? == tag::HELLO
            && hello.word().map_err(|error| describe_io(&error))? == protocol::VERSION
            && hello.text().map_err(|error| describe_io(&error))? == self.identity
            && hello.word().map_err(|error| describe_io(&error))? as usize == self.entries.len();
        if !expected || hello.end().is_err() {
            return Err("the host and the interface describe different builds".into());
        }
        Ok(process)
    }
}

fn panic_message(frame: &mut Reader<'_>) -> io::Result<String> {
    let message = frame.optional_text()?;
    frame.end()?;
    Ok(match message {
        Some(text) => format!("proc macro panicked: {text}"),
        None => "proc macro panicked".into(),
    })
}

fn notification(frame: &mut Reader<'_>, errors: &mut Vec<String>) -> io::Result<()> {
    match frame.byte()? {
        notify::DIAGNOSTIC => diagnostic(frame, errors, 0)?,
        notify::ENVIRONMENT => {
            frame.text()?;
            frame.optional_text()?;
        }
        notify::PATH => {
            frame.text()?;
        }
        _ => return Err(invalid("unknown host notification")),
    }
    Ok(())
}

fn diagnostic(frame: &mut Reader<'_>, errors: &mut Vec<String>, depth: usize) -> io::Result<()> {
    if depth > protocol::MAX_DEPTH {
        return Err(invalid("host diagnostic nesting limit exceeded"));
    }
    let level = frame.byte()?;
    let message = frame.text()?;
    for _ in 0..frame.word()? {
        frame.word()?;
    }
    match level {
        0 => errors.push(message.to_owned()),
        1 => eprintln!("warning: {message}"),
        2 => eprintln!("note: {message}"),
        3 => eprintln!("help: {message}"),
        _ => return Err(invalid("unknown host diagnostic level")),
    }
    for _ in 0..frame.word()? {
        diagnostic(frame, errors, depth + 1)?;
    }
    Ok(())
}
