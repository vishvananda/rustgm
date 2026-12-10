//! Borrowed and owned storage keep distinct creation and transfer coordinates.
use super::{Body, Sites, Stage, g, s};
use crate::lower::crate_originals::lexical;

pub(super) fn emit(
    stage: &mut Stage,
    body: &Body,
    raw: &mut s::Original,
    sites: &mut Sites,
) -> Result<(), &'static str> {
    let storage = body
        .storage
        .as_ref()
        .ok_or("source original has no actual lexical storage facts")?;
    stage.reserve_vec_exact(&mut raw.scopes, storage.scopes.len())?;
    for scope in &storage.scopes {
        stage.charge(1)?;
        raw.scopes.push(g::Scope {
            parent: scope.parent.map(|parent| parent.0),
            kind: lexical::kind(scope.kind),
            site: sites.body(stage, scope.source)?,
        });
    }
    stage.reserve_vec_exact(&mut raw.exits, storage.exits.len())?;
    for exit in &storage.exits {
        stage.charge(1)?;
        raw.exits.push(g::Exit {
            location: lexical::location(exit.location),
            end: lexical::end(exit.end, stage.declaration_policies())?,
        });
    }
    stage.reserve_vec_exact(&mut raw.temporaries, body.temporaries.len())?;
    for temp in &body.temporaries {
        stage.charge(1)?;
        let site = sites.body(stage, temp.source)?;
        raw.temporaries.push(lexical::temporary(temp, site));
    }
    if let Some(actual) = &body.owned {
        stage.reserve(size_of::<s::OwnedValues>())?;
        let mut owned = s::OwnedValues {
            created: Vec::new(),
            returned: Vec::new(),
        };
        stage.reserve_vec_exact(&mut owned.created, actual.created.len())?;
        for temp in &actual.created {
            stage.charge(1)?;
            let site = sites.body(stage, temp.source)?;
            owned.created.push(lexical::temporary(temp, site));
        }
        stage.reserve_vec_exact(&mut owned.returned, actual.returned.len())?;
        for release in &actual.returned {
            stage.charge(1)?;
            owned.returned.push(s::Release {
                value: release.value.0,
                location: lexical::location(release.location),
                exits_before: release.exits_before,
            });
        }
        raw.owned = Some(owned);
    }
    Ok(())
}
