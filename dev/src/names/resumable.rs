use super::{Error, FileId, Graph, Offset, Result, Site, Syntax};

impl Graph {
    pub(super) fn index_coroutine_markers(&mut self) -> Result {
        for index in 0..self.modules.files.len() {
            let file = FileId::new(index);
            let count = self
                .modules
                .file(file)
                .configuration
                .coroutine_markers()
                .len();
            for index in 0..count {
                let unit = self.modules.file(file);
                let (owner, offset, word) = unit.configuration.coroutine_markers()[index];
                if let Some(node) = unit.unwrap(owner) {
                    self.index_coroutine_marker(Site { file, node }, offset, word)?;
                }
            }
        }
        Ok(())
    }

    fn index_coroutine_marker(&mut self, mut site: Site, offset: Offset, word: bool) -> Result {
        if let Syntax::Statement(expression, _) = self.syntax(site)
            && let Some(expression) = self.unwrapped(Site {
                node: expression,
                ..site
            })
        {
            site = expression;
        }
        let permits = |feature| {
            self.requests_feature(feature)
                || self
                    .expansion
                    .as_ref()
                    .is_some_and(|expansion| expansion.permits_feature(site.file, offset, feature))
        };
        let message = match self.syntax(site) {
            Syntax::Closure {
                asynchronous: false,
                ..
            } if !permits("stmt_expr_attributes") => {
                "source expression attributes require stmt_expr_attributes"
            }
            Syntax::Closure {
                asynchronous: false,
                ..
            } if !permits("coroutines") => "coroutine attribute requires coroutines",
            Syntax::Closure {
                asynchronous: false,
                ..
            } if !word => "malformed coroutine attribute input",
            Syntax::Closure {
                asynchronous: false,
                ..
            } => {
                if self
                    .coroutine_closures
                    .get_or_insert_with(Box::default)
                    .insert(site)
                {
                    return Ok(());
                }
                "multiple coroutine attributes on one closure"
            }
            _ => "coroutine attribute requires a closure",
        };
        Err(Error::new(site.file, offset, message))
    }

    pub(super) fn is_coroutine_closure(&self, site: Site) -> bool {
        self.coroutine_closures
            .as_ref()
            .is_some_and(|closures| closures.contains(&site))
    }
}
