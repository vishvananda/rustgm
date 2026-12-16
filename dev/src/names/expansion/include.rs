use crate::source::Missing;
use std::path::{Path, PathBuf};

#[expect(
    clippy::unnecessary_debug_formatting,
    reason = "include diagnostics quote and escape paths including non-UTF-8 bytes"
)]
pub(super) fn quoted_path(path: &Path) -> String {
    format!("{path:?}")
}

use crate::parser::ItemOwner;
use crate::source::Source;
use crate::syntax::Relocation;

use super::{
    Context, Error, ExpandResult, FileId, Location, MacroSite, NodeId, NonZeroU32, Offset, Origin,
    OutputMarks, Session, Span, Task, load,
};

impl Session<'_> {
    pub(super) fn include_source(
        &mut self,
        task: Task,
        context: Context,
        path: NodeId,
        name: &str,
        argument_offset: Offset,
        retire: Vec<(NodeId, NodeId)>,
    ) -> ExpandResult<()> {
        let file_id = task.site.file;
        let template_id = FileId::new(self.graph.modules.files.len());
        let requested = self.resource_path(context, name, argument_offset)?;
        if !matches!(
            task.grammar,
            MacroSite::Items(ItemOwner::Free) | MacroSite::Expression | MacroSite::Statements
        ) {
            return Err(self.error(
                template_id,
                0,
                "include supports module items or an expression",
                Some(context),
            ));
        }
        let canonical = if let Some(cached) = self.include_requests.get(&requested) {
            cached.clone()
        } else {
            let canonical = self
                .provider
                .canonical_path(&requested)
                .map_err(|cause| {
                    self.error(
                        template_id,
                        0,
                        format!(
                            "locating included source {}: {cause}",
                            quoted_path(&requested)
                        ),
                        Some(context),
                    )
                })?
                .ok_or_else(|| {
                    self.error(
                        template_id,
                        0,
                        format!("included source {} does not exist", quoted_path(&requested)),
                        Some(context),
                    )
                })?;
            self.include_requests
                .insert(requested.clone(), canonical.clone());
            canonical
        };
        let key = (canonical, task.grammar);
        let source_id = if let Some(&source_id) = self.include_templates.get(&key) {
            source_id
        } else {
            let bytes = self.provider.read(&key.0).map_err(|cause| {
                self.error(
                    template_id,
                    0,
                    format!(
                        "reading included source {}: {cause}",
                        quoted_path(&requested)
                    ),
                    Some(context),
                )
            })?;
            let source = Source::from_bytes_in(bytes, self.graph.edition()).map_err(|cause| {
                self.expansion.diagnostic(
                    self.graph,
                    Error::source(template_id, cause),
                    Some(context),
                )
            })?;
            let atomic = self.graph.modules.files[0].configuration.atomic_feature;
            let template = load::File::include_template(
                source,
                requested.clone(),
                task.grammar,
                self.options,
                &mut self.graph.names,
                atomic,
            )
            .map_err(|error| self.diagnostic(template_id, error, Some(context)))?;
            self.graph.modules.files.push(template);
            self.expansion.origins.push(Vec::new());
            self.include_templates.insert(key, template_id);
            self.expansion.calls[context as usize - 1].parser_calls += 1;
            template_id
        };
        self.include_paths.insert(context, requested);
        self.append(file_id, "\n", context)?;
        let original = Span {
            start: 0,
            end: self.graph.modules.file(source_id).source.len(),
        };
        let generated = self.copy(file_id, source_id, original, context)?;
        self.expansion.calls[context as usize - 1].generated = generated;
        self.expansion.origins[file_id.index()].push(Origin {
            span: generated,
            file: source_id,
            source: original,
            context: None,
            include: NonZeroU32::new(context),
        });
        let files = &mut self.graph.modules.files;
        let (target, source) = if file_id < source_id {
            let (targets, sources) = files.split_at_mut(source_id.index());
            (&mut targets[file_id.index()], &sources[0])
        } else {
            let (sources, targets) = files.split_at_mut(file_id.index());
            (&mut targets[0], &sources[source_id.index()])
        };
        for (first, last) in retire {
            target
                .configuration
                .disable(target.arena.len(), first, last);
        }
        let marks = OutputMarks::new(target);
        let relocation = Relocation {
            from: 0,
            to: generated.start,
        };
        let (installed, bases) = target.arena.install_all(&source.arena, relocation)?;
        target.configuration.install(
            &source.configuration,
            &installed,
            bases,
            relocation,
            source.arena.len(),
            target.arena.len(),
        );
        let template = source
            .expansion
            .as_ref()
            .ok_or(Missing("expansion state"))?;
        let output = installed.node(template.root);
        let events: Vec<_> = template
            .events
            .iter()
            .map(|event| event.relocated(|node| installed.node(node)))
            .collect();
        self.install_output(task, context, path, output, events, &marks)
    }

    pub(super) fn include_request_at(
        &self,
        mut context: Context,
        physical: FileId,
    ) -> Option<&PathBuf> {
        let mut remaining = context;
        while remaining != 0 {
            let call = &self.expansion.calls[remaining as usize - 1];
            if let Some(requested) = self.include_paths.get(&remaining)
                && self
                    .expansion
                    .origin(Location {
                        file: call.site.file,
                        offset: call.generated.start,
                    })
                    .is_some_and(|origin| origin.file == physical)
            {
                context = remaining;
                return self.include_paths.get(&context).or(Some(requested));
            }
            remaining = call.parent;
        }
        None
    }
}
