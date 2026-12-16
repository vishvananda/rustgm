use crate::lexer::Kind;
use crate::source::Source;
use crate::token_tree::{Delimiter, Siblings, Tree, TreeId, TreeKind};

use super::{
    Attributes, BodyAttribute, Error, Graph, ItemKind, Levels, LintKind, Missing, Offset, Result,
    Site, literal,
};

impl Attributes {
    pub(super) fn check_primitive_documentation(
        &self,
        graph: &Graph,
        site: Site,
        attr: BodyAttribute,
        (value, name_value): (Option<TreeId>, bool),
        seen: &mut crate::fasthash::HashSet<Site>,
    ) -> Result<()> {
        let error = |message| Error::new(site.file, attr.offset, message).into();
        if attr.unsafe_wrapped {
            return Err(error(
                "primitive documentation requires an ordinary string value",
            ));
        }
        if !graph.requests_feature("rustc_attrs")
            && !graph
                .expansion
                .as_ref()
                .ok_or(Missing("macro expansion state"))?
                .permits_feature(site.file, attr.offset, "rustc_attrs")
        {
            return Err(error("primitive documentation requires rustc_attrs"));
        }
        if !matches!(graph.item_kind_at(site), Some(ItemKind::Module(..))) {
            return Err(error("primitive documentation requires an actual module"));
        }
        if !name_value {
            return Err(error(
                "primitive documentation requires a name-value string",
            ));
        }
        let file = graph.modules.file(site.file);
        let token = value.and_then(|value| file.arena.forest.nodes[value as usize].lexed());
        let Some(token) =
            token.filter(|token| matches!(token.token.kind, Kind::String | Kind::RawString))
        else {
            return Err(error("primitive documentation requires a string literal"));
        };
        literal::decode(&file.source, token).map_err(|diagnostic| {
            Self::diagnostic(graph, site.file, diagnostic.offset, diagnostic.message)
        })?;
        if !seen.insert(site) {
            return Err(error("duplicate rustc_doc_primitive attribute"));
        }
        Ok(())
    }

    pub(super) fn check_documentation(
        &mut self,
        graph: &Graph,
        site: Site,
        levels: Levels,
        attr: BodyAttribute,
        (group, end): (TreeId, Offset),
    ) -> Result<()> {
        let file = graph.modules.file(site.file);
        let source = &file.source;
        let mut options = file.arena.forest.group_contents(group);
        let error = |at, message| Error::new(site.file, at, message).into();
        let allowed = |feature: &str, at| {
            graph.requests_feature(feature)
                || graph
                    .expansion
                    .as_ref()
                    .unwrap()
                    .permits_feature(site.file, at, feature)
        };
        while let Some((_, option)) = options.next() {
            let mut input = options.clone();
            while options.peek().is_some() && !options.eat(source, Kind::Punctuation, ",") {
                options.next();
            }
            let name = source.spelling(option.span);
            let feature = match name {
                "cfg" | "auto_cfg" => "doc_cfg",
                "notable_trait" => "doc_notable_trait",
                _ => continue,
            };
            if attr.unsafe_wrapped {
                return Err(error(
                    attr.offset,
                    "doc cannot use an unsafe attribute wrapper",
                ));
            }
            if !allowed(feature, attr.offset) {
                return Err(error(
                    attr.offset,
                    "documentation option requires its feature or actual macro allowance",
                ));
            }
            let warning = match name {
                "cfg" => {
                    let Some((id, _)) = paren(&mut input).filter(|_| at_option_end(source, &input))
                    else {
                        return Err(error(
                            attr.offset,
                            "doc(cfg) requires one parenthesized predicate",
                        ));
                    };
                    let mut terms = input.children(id);
                    crate::cfg::Options::default()
                        .documentation_predicate(source, &mut terms, end, &allowed)
                        .map_err(|diagnostic| error(diagnostic.offset, diagnostic.message))?;
                    Ok(())
                }
                "auto_cfg" => auto_cfg(source, &mut input),
                _ if at_option_end(source, &input) => Ok(()),
                _ => Err("doc(notable_trait) takes no arguments"),
            };
            if let Err(message) = warning {
                self.lint(
                    graph,
                    site.file,
                    attr.offset,
                    LintKind::InvalidDocAttributes,
                    levels,
                    message,
                )?;
            }
        }
        Ok(())
    }
}

fn at_option_end(source: &Source, input: &Siblings<'_>) -> bool {
    input
        .peek()
        .is_none_or(|(_, tree)| tree.is(source, Kind::Punctuation, ","))
}

fn paren<'a>(input: &mut Siblings<'a>) -> Option<(TreeId, &'a Tree)> {
    input
        .next()
        .filter(|&(_, tree)| matches!(tree.kind, TreeKind::Group(Delimiter::Paren)))
}

fn auto_cfg(source: &Source, input: &mut Siblings<'_>) -> std::result::Result<(), &'static str> {
    if at_option_end(source, input) {
        return Ok(());
    }
    if input.eat(source, Kind::Punctuation, "=") {
        return match input.next() {
            Some((_, tree))
                if matches!(source.spelling(tree.span), "true" | "false")
                    && at_option_end(source, input) =>
            {
                Ok(())
            }
            _ => Err("doc(auto_cfg) requires a boolean value"),
        };
    }
    let Some((group, _)) = paren(input).filter(|_| at_option_end(source, input)) else {
        return Err("doc(auto_cfg) requires a boolean or a parenthesized list");
    };
    let mut options = input.children(group);
    while let Some((_, option)) = options.next() {
        if !matches!(source.spelling(option.span), "hide" | "show") {
            return Err("doc(auto_cfg) accepts only hide and show");
        }
        let Some((group, _)) = paren(&mut options) else {
            return Err("doc(auto_cfg) hide and show require a parenthesized list");
        };
        auto_cfg_names(source, options.children(group))?;
        if options.peek().is_some() && !options.eat(source, Kind::Punctuation, ",") {
            return Err("expected a comma in doc(auto_cfg)");
        }
    }
    Ok(())
}

fn auto_cfg_names(
    source: &Source,
    mut names: Siblings<'_>,
) -> std::result::Result<(), &'static str> {
    let mut has_name = false;
    while let Some((_, name)) = names.next() {
        if source.spelling(name.span) == "values" && !at_option_end(source, &names) {
            let Some((group, _)) = paren(&mut names) else {
                return Err("doc(auto_cfg) hide and show require cfg names or values");
            };
            if !has_name {
                return Err("doc(auto_cfg) values require a preceding cfg name");
            }
            auto_cfg_values(source, names.children(group))?;
            names.eat(source, Kind::Punctuation, ",");
            if names.peek().is_some() {
                return Err("doc(auto_cfg) values must be the last item");
            }
            break;
        }
        if !matches!(
            name.kind,
            TreeKind::Leaf(Kind::Identifier | Kind::RawIdentifier)
        ) || names.peek().is_some() && !names.eat(source, Kind::Punctuation, ",")
        {
            return Err("doc(auto_cfg) hide and show require cfg names or values");
        }
        has_name = true;
    }
    Ok(())
}

fn auto_cfg_values(
    source: &Source,
    mut values: Siblings<'_>,
) -> std::result::Result<(), &'static str> {
    let invalid = "doc(auto_cfg) values require strings, any(), or none()";
    let (mut any, mut named) = (false, false);
    while let Some((_, value)) = values.next() {
        match value.kind {
            TreeKind::Leaf(Kind::String | Kind::RawString) => named = true,
            TreeKind::Leaf(Kind::Identifier)
                if matches!(source.spelling(value.span), "any" | "none") =>
            {
                let Some((group, _)) = paren(&mut values) else {
                    return Err(invalid);
                };
                if values.children(group).peek().is_some() {
                    return Err(invalid);
                }
                any |= source.spelling(value.span) == "any";
            }
            _ => return Err(invalid),
        }
        if any && named {
            return Err("doc(auto_cfg) cannot mix any() with named values");
        }
        if values.peek().is_some() && !values.eat(source, Kind::Punctuation, ",") {
            return Err(invalid);
        }
    }
    Ok(())
}
