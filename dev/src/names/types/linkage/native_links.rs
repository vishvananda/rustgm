use std::io::{self, Write};

use crate::lexer::Kind as TokenKind;
use crate::names::load::File;
use crate::names::metadata::{Reader, WireResult, Writer};
use crate::syntax::configuration::BodyAttribute;
use crate::token_tree::{Delimiter, TreeKind};

use super::{
    BodyAttributeKind, FileId, Graph, HashSet, ItemKind, LinkageAttribute, Literal, Result, Site,
    StringKind,
};

#[derive(Default)]
pub(crate) struct NativeLinks {
    libraries: Vec<NativeLibrary>,
    unwind: bool,
    personality: bool,
}

#[derive(PartialEq, Eq, Hash)]
struct NativeLibrary {
    kind: &'static str,
    name: Box<str>,
}

impl Graph {
    pub(crate) fn native_links(&self, cfg: &crate::cfg::Options) -> Result<NativeLinks> {
        let mut links = Vec::new();
        let mut seen = HashSet::default();
        let mut bytes = 0;
        for (index, file) in self.modules.files.iter().enumerate() {
            let id = FileId::new(index);
            for &(node, attr) in &file.configuration.body_attributes {
                let BodyAttributeKind::Linkage(LinkageAttribute::NativeLibrary, group) = attr.kind
                else {
                    continue;
                };
                let Some(node) = file.unwrap(node) else {
                    continue;
                };
                let fail = |message| self.project_type_diagnostic(id, attr.offset, message);
                let site = Site { file: id, node };
                if attr.unsafe_wrapped
                    || !matches!(self.item_kind_at(site), Some(ItemKind::ExternBlock(..)))
                {
                    return Err(fail("link attribute requires a foreign block"));
                }
                let group = group.ok_or_else(|| fail("expected link attribute arguments"))?;
                if let Some(library) = self.native_library(cfg, file, id, attr, group)?
                    && seen.insert((library.kind, library.name.clone()))
                {
                    bytes += library.name.len();
                    if links.len() == 1_024 || bytes > 65_536 {
                        return Err(fail("native link manifest exceeds dependency budget"));
                    }
                    links.push(library);
                }
            }
        }
        let personality = cfg.unwind
            && self
                .role(crate::names::source_bindings::Role::EhPersonality)
                .and_then(|def| self.def(def).site)
                .is_some_and(|site| {
                    matches!(
                        self.item_kind_at(site),
                        Some(ItemKind::Function { body: Some(_), .. })
                    )
                });
        Ok(NativeLinks {
            libraries: links,
            unwind: cfg.unwind,
            personality,
        })
    }

    fn native_library(
        &self,
        cfg: &crate::cfg::Options,
        file: &File,
        id: FileId,
        attr: BodyAttribute,
        group: u32,
    ) -> Result<Option<NativeLibrary>> {
        let fail = |message| self.project_type_diagnostic(id, attr.offset, message);
        let forest = &file.arena.forest;
        let mut terms = forest.group_contents(group);
        let (mut name, mut kind, mut modifiers, mut enabled) = (None, None, None, None);
        while let Some((_, key)) = terms.next() {
            let value = |terms: &mut crate::token_tree::Siblings<'_>| {
                if !terms.eat(&file.source, TokenKind::Punctuation, "=") {
                    return Err(fail("expected a link attribute key and value"));
                }
                let token = terms.next().and_then(|(_, tree)| tree.lexed());
                let Some(Literal::String(StringKind::Utf8, bytes)) = token
                    .and_then(|token| crate::literal::decode(&file.source, token).ok().flatten())
                else {
                    return Err(fail("expected a link attribute string literal"));
                };
                String::from_utf8(bytes.into_owned())
                    .map_err(|_| fail("invalid UTF-8 in link attribute"))
            };
            match file.source.spelling(key.span) {
                "name" if name.is_none() => name = Some(value(&mut terms)?),
                "kind" if kind.is_none() => kind = Some(value(&mut terms)?),
                "modifiers" if modifiers.is_none() => modifiers = Some(value(&mut terms)?),
                "cfg" if enabled.is_none() => {
                    if !self.requests_feature("link_cfg") {
                        return Err(fail("link cfg predicate requires the link_cfg feature"));
                    }
                    let Some((group, token)) = terms.next() else {
                        return Err(fail("expected a link cfg predicate"));
                    };
                    if !matches!(token.kind, TreeKind::Group(Delimiter::Paren)) {
                        return Err(fail("expected a link cfg predicate"));
                    }
                    let (value, _) = cfg
                        .expanded_argument(
                            &file.source,
                            &mut forest.group_contents(group),
                            token.span.end - 1,
                            None,
                        )
                        .map_err(|error| {
                            self.project_type_diagnostic(id, error.offset, error.message)
                        })?;
                    enabled = Some(value);
                }
                _ => return Err(fail("invalid or duplicate link attribute key")),
            }
            if !terms.eat(&file.source, TokenKind::Punctuation, ",") && terms.peek().is_some() {
                return Err(fail("expected a comma between link attribute arguments"));
            }
        }
        if enabled == Some(false) {
            return Ok(None);
        }
        let kind = match kind.as_deref().unwrap_or("dylib") {
            "static" => "static",
            "dylib" => "dylib",
            _ => return Err(fail("unsupported native library kind")),
        };
        if modifiers.is_some() {
            return Err(fail(
                "native link modifiers are unsupported for this target profile",
            ));
        }
        let name = name
            .filter(|name| !name.is_empty() && name.len() <= 4096 && !name.contains('\0'))
            .ok_or_else(|| fail("invalid native library name"))?;
        Ok(Some(NativeLibrary {
            kind,
            name: name.into_boxed_str(),
        }))
    }
}

impl NativeLinks {
    pub(in crate::names) fn write_hosted(&self, out: &mut Writer) -> WireResult<()> {
        out.byte(u8::from(self.unwind));
        out.byte(u8::from(self.personality));
        out.count(self.libraries.len())?;
        for (is_static, name) in self.libraries() {
            out.byte(u8::from(is_static));
            out.string(name)?;
        }
        Ok(())
    }

    pub(in crate::names) fn read_hosted(input: &mut Reader<'_>) -> WireResult<Self> {
        let unwind = input.boolean()?;
        let personality = input.boolean()?;
        let count = input.count(5)?;
        if count > 1_024 || (personality && !unwind) {
            return Err("invalid hosted native link manifest");
        }
        let mut libraries = Vec::with_capacity(count);
        let mut bytes = 0;
        for _ in 0..count {
            let kind = if input.boolean()? { "static" } else { "dylib" };
            let name = input.string()?;
            bytes += name.len();
            if name.is_empty() || name.len() > 4096 || bytes > 65_536 || name.contains('\0') {
                return Err("invalid hosted native library name");
            }
            libraries.push(NativeLibrary {
                kind,
                name: name.into(),
            });
        }
        Ok(Self {
            libraries,
            unwind,
            personality,
        })
    }

    pub(crate) fn links_libc(&self) -> bool {
        self.libraries
            .iter()
            .any(|lib| lib.kind == "dylib" && &*lib.name == "c")
    }

    /// The native libraries in link order, each with whether it is static.
    pub(crate) fn libraries(&self) -> impl Iterator<Item = (bool, &str)> {
        self.libraries
            .iter()
            .map(|library| (library.kind == "static", &*library.name))
    }

    /// Whether the program's unwind tables must name Rust's personality.
    pub(crate) fn rust_personality(&self) -> bool {
        self.personality
    }

    pub(crate) fn extend(&mut self, other: Self) {
        self.unwind |= other.unwind;
        self.personality |= other.personality;
        for library in other.libraries {
            if !self.libraries.contains(&library) {
                self.libraries.push(library);
            }
        }
    }

    pub(crate) fn write(self, out: impl Write) -> io::Result<()> {
        let mut out = io::BufWriter::new(out);
        if self.unwind {
            let personality = if self.personality {
                "\"rust_eh_personality\""
            } else {
                "null"
            };
            write!(
                out,
                "{{\"schema\":2,\"target\":\"x86_64-linux\",\"panic\":\"unwind\",\"personality\":{personality},\"libraries\":["
            )?;
        } else {
            out.write_all(b"{\"schema\":1,\"target\":\"x86_64-linux\",\"libraries\":[")?;
        }
        for (index, library) in self.libraries.into_iter().enumerate() {
            if index != 0 {
                out.write_all(b",")?;
            }
            write!(out, "{{\"kind\":\"{}\",\"name\":\"", library.kind)?;
            for byte in library.name.bytes() {
                match byte {
                    b'"' | b'\\' => out.write_all(&[b'\\', byte])?,
                    0..=31 => write!(out, "\\u{byte:04x}")?,
                    _ => out.write_all(&[byte])?,
                }
            }
            out.write_all(b"\"}")?;
        }
        out.write_all(b"]}\n")?;
        out.flush()
    }
}
