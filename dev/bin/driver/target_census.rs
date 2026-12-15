use std::ffi::OsString;
use std::fs::File;
use std::path::{Path, PathBuf};

use super::{Failure, names};

#[derive(Default)]
pub(super) struct Options {
    path: Option<PathBuf>,
    target_intrinsics: bool,
}

impl Options {
    pub(super) fn parse(
        &mut self,
        option: &[u8],
        args: &mut impl Iterator<Item = OsString>,
    ) -> Result<(), Failure> {
        match option {
            b"--export-census" => {
                let path = args
                    .next()
                    .ok_or(Failure::Usage("expected an export census path"))?;
                if self.path.replace(path.into()).is_some() {
                    return Err(Failure::Usage("expected at most one export census path"));
                }
            }
            b"--target-intrinsics" => {
                if std::mem::replace(&mut self.target_intrinsics, true) {
                    return Err(Failure::Usage(
                        "expected at most one target intrinsic census",
                    ));
                }
            }
            _ => unreachable!(),
        }
        Ok(())
    }

    pub(super) fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    pub(super) fn validate(&self, analysis_available: bool) -> Result<(), Failure> {
        if self.path.is_some() != self.target_intrinsics
            || self.target_intrinsics && !analysis_available
        {
            return Err(Failure::Usage(
                "target intrinsic analysis requires --emit-lowir, --source-core and --export-census without artifact outputs",
            ));
        }
        Ok(())
    }
}

pub(super) fn write(path: &Path, census: names::TargetIntrinsicCensus) -> Result<(), Failure> {
    let error = |error| Failure::Write("target intrinsic census", error);
    census
        .write(File::create(path).map_err(error)?)
        .map_err(error)?;
    Err(Failure::TargetCensus(path.into()))
}
