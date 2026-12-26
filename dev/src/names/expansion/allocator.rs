use crate::source::Missing;
use std::fmt::Write as _;

use super::{
    ExpandResult, HashMap, ItemKind, ModuleId, Offset, Session, Site, Snapshot, Syntax, derives,
};

#[derive(Default)]
pub(super) struct Attributes {
    pending: HashMap<Site, (Offset, bool)>,
    selected: [Option<Provider>; 2],
    duplicate: Option<(Site, Offset)>,
}

#[derive(Clone, Copy)]
struct Provider {
    site: Site,
    module: ModuleId,
    lexical: Snapshot,
    offset: Offset,
}

impl Attributes {
    pub(super) fn record(&mut self, site: Site, offset: Offset, handler: bool) -> bool {
        self.pending.insert(site, (offset, handler)).is_none()
    }

    pub(super) fn remove(&mut self, site: Site) {
        self.pending.remove(&site);
    }

    pub(super) fn item(&mut self, site: Site, module: ModuleId, lexical: Snapshot) {
        let Some((offset, handler)) = self.pending.remove(&site) else {
            return;
        };
        let entry = &mut self.selected[usize::from(handler)];
        if entry.is_some() {
            self.duplicate.get_or_insert((site, offset));
        } else {
            *entry = Some(Provider {
                site,
                module,
                lexical,
                offset,
            });
        }
    }
}

impl Session<'_> {
    pub(super) fn expand_allocator_attributes(&mut self) -> ExpandResult<()> {
        let Some(attributes) = self.allocator_attributes.take() else {
            return Ok(());
        };
        if let Some((site, offset)) = attributes.duplicate {
            return Err(self.error(
                site.file,
                offset,
                "allocator attribute requires a unique provider",
                None,
            ));
        }
        if let Some((&site, &(offset, _))) = attributes
            .pending
            .iter()
            .min_by_key(|(site, _)| (site.file, site.node.index()))
        {
            return Err(self.error(
                site.file,
                offset,
                "allocator attribute requires an item",
                None,
            ));
        }
        let [allocator, handler] = attributes.selected;
        if let Some(provider) = allocator {
            self.expand_allocator(provider, false)?;
            self.expansion.global_allocator = true;
        }
        if let Some(provider) = handler {
            self.expand_allocator(provider, true)?;
        }
        Ok(())
    }

    fn expand_allocator(&mut self, provider: Provider, handler: bool) -> ExpandResult<()> {
        let Provider {
            site,
            module,
            lexical,
            offset,
        } = provider;
        let attribute = if handler {
            "alloc_error_handler"
        } else {
            "global_allocator"
        };
        let fail = |session: &Self, message| session.error(site.file, offset, message, None);
        if handler && !self.graph.requests_feature(attribute) {
            return Err(fail(
                self,
                "alloc_error_handler requires the alloc_error_handler feature",
            ));
        }
        let attribute_name = self.graph.names.intern(attribute);
        let selected = self
            .derive_macro(module, lexical, &[attribute_name], false)
            .ok_or_else(|| fail(self, "unresolved allocator attribute macro"))?;
        if self
            .expansion
            .source_builtin(selected)
            .is_none_or(|builtin| builtin.name() != attribute)
        {
            return Err(fail(
                self,
                "allocator attribute must come from the selected source provider",
            ));
        }
        let file = self.graph.modules.file(site.file);
        let Syntax::Item(id, _) = file.arena.node(site.node).kind else {
            unreachable!()
        };
        let item = &file.arena.items.records[id.0 as usize];
        let valid = if handler {
            matches!(item.kind, ItemKind::Function { body: Some(_), .. })
        } else {
            matches!(item.kind, ItemKind::Static { value: Some(_), .. })
        };
        if !valid {
            return Err(fail(
                self,
                if handler {
                    "alloc_error_handler requires a function definition"
                } else {
                    "global_allocator requires a static definition"
                },
            ));
        }
        let name = file
            .source
            .spelling(item.name.ok_or(Missing("macro item name"))?);
        let text = if handler {
            error_handler(name)
        } else {
            allocator_hooks(name)?
        };
        let original = file.span(site.node);
        self.parse_generated_items(
            (site, module, lexical),
            selected,
            original,
            derives::Implementation::with_private_names(text),
        )
    }
}

fn allocator_hooks(name: &str) -> ExpandResult<String> {
    let mut text = String::from("const _: () = {");
    let layout = "::core::alloc::Layout::from_size_alignment_unchecked($size, $align)";
    let alignment = "::core::mem::Alignment";
    let pointer = "::core::ptr::NonNull<u8>";
    let trait_path = "::core::alloc::GlobalAlloc";
    // The hook parameters preserve the Rust ABI of alloc's foreign declarations.
    // GlobalAlloc supplies the default zeroing and reallocation behavior.
    for (method, parameters, result, arguments) in [
        (
            "alloc",
            format!("$size: usize, $align: {alignment}"),
            " -> *mut u8",
            layout.to_owned(),
        ),
        (
            "alloc_zeroed",
            format!("$size: usize, $align: {alignment}"),
            " -> *mut u8",
            layout.to_owned(),
        ),
        (
            "dealloc",
            format!("$ptr: {pointer}, $size: usize, $align: {alignment}"),
            "",
            format!("$ptr.as_ptr(), {layout}"),
        ),
        (
            "realloc",
            format!("$ptr: {pointer}, $size: usize, $align: {alignment}, $new_size: usize"),
            " -> *mut u8",
            format!("$ptr.as_ptr(), {layout}, $new_size"),
        ),
    ] {
        writeln!(text, "#[unsafe(export_name = \"__rust_{method}\")] unsafe fn $hook_{method}({parameters}){result} {{
            unsafe {{ {trait_path}::{method}(&*(&raw const {name}), {arguments}) }}
        }}").map_err(|_| Missing("allocator hook spelling"))?;
    }
    writeln!(text, "#[unsafe(export_name = \"__rust_no_alloc_shim_is_unstable_v2\")] fn $hook_marker() {{}}\n}};").map_err(|_| Missing("allocator marker spelling"))?;
    Ok(text)
}

fn error_handler(name: &str) -> String {
    format!(
        "const _: () = {{
        #[unsafe(export_name = \"__rust_alloc_error_handler\")]
        fn $allocation_error($size: usize, $align: usize) -> ! {{
            {name}(unsafe {{ ::core::alloc::Layout::from_size_align_unchecked($size, $align) }})
        }}
    }};"
    )
}
