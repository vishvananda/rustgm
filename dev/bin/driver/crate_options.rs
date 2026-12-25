//! Crate identity and source-profile options. Resolve the provider and
//! the emitted library separately. An inspection may need only the former.
use super::{Failure, Mode};
use crate::names;
use std::ffi::OsString;

#[derive(Default)]
pub(super) struct Options {
    pub(super) crate_name: Option<String>,
    pub(super) source_core: Option<String>,
    pub(super) library: bool,
    source_client: Option<names::CrateIdentity>,
    source_profile: Option<String>,
    disambiguator: Option<String>,
}

impl Options {
    pub(super) fn parse(
        &mut self,
        bytes: &[u8],
        args: &mut impl Iterator<Item = OsString>,
    ) -> Result<bool, Failure> {
        let Self {
            crate_name,
            source_core,
            source_client,
            source_profile,
            library,
            disambiguator,
        } = self;
        if bytes == b"--crate-name" {
            let name = args
                .next()
                .ok_or(Failure::Usage("expected a name after --crate-name"))?;
            let name = name
                .into_string()
                .map_err(|_| Failure::Usage("invalid crate name"))?;
            if crate_name.replace(name).is_some() {
                return Err(Failure::Usage("expected at most one --crate-name option"));
            }
        } else if bytes == b"--source-core" {
            let identity = args
                .next()
                .ok_or(Failure::Usage("expected a source core identity"))?;
            let identity = identity
                .into_string()
                .map_err(|_| Failure::Usage("invalid source core identity"))?;
            if source_core.replace(identity).is_some() {
                return Err(Failure::Usage("expected at most one source core identity"));
            }
        } else if bytes == b"--source-client" {
            let value = args
                .next()
                .and_then(|arg| arg.into_string().ok())
                .ok_or(Failure::Usage("expected a source client provider identity"))?;
            let (name, disambiguator) = value
                .split_once('@')
                .ok_or(Failure::Usage("invalid source client provider identity"))?;
            let identity = names::LibraryIdentity::new(name, disambiguator)
                .ok_or(Failure::Usage("invalid source client provider identity"))?;
            if source_client
                .replace(identity.crate_identity().clone())
                .is_some()
            {
                return Err(Failure::Usage(
                    "expected at most one source client identity",
                ));
            }
        } else if bytes == b"--source-profile" {
            let value = args
                .next()
                .and_then(|arg| arg.into_string().ok())
                .ok_or(Failure::Usage("expected a source profile"))?;
            if source_profile.replace(value).is_some() {
                return Err(Failure::Usage("expected at most one source profile"));
            }
        } else if bytes == b"--crate-type=lib" {
            if std::mem::replace(library, true) {
                return Err(Failure::Usage("expected at most one --crate-type option"));
            }
        } else if bytes == b"--crate-disambiguator" {
            let value = args
                .next()
                .ok_or(Failure::Usage(
                    "expected a value after --crate-disambiguator",
                ))?
                .into_string()
                .map_err(|_| Failure::Usage("invalid crate disambiguator"))?;
            if disambiguator.replace(value).is_some() {
                return Err(Failure::Usage(
                    "expected at most one --crate-disambiguator option",
                ));
            }
        } else {
            return Ok(false);
        }
        Ok(true)
    }

    fn supports_identity(&self, mode: &Mode) -> bool {
        self.source_core.is_some() && matches!(mode, Mode::Names(_))
            || matches!(
                mode,
                Mode::ExpandedCrate(_)
                    | Mode::Types(_)
                    | Mode::Semantics(..)
                    | Mode::BodyIr(_)
                    | Mode::LowIr(_)
                    | Mode::Constants(_)
                    | Mode::Layouts(_)
                    | Mode::Patterns(_)
                    | Mode::Ownership(_)
                    | Mode::Loans(_)
                    | Mode::Regions(_)
            )
    }

    pub(super) fn configure(
        &self,
        mode: &Mode,
        interface: bool,
        has_guests: bool,
        options: &mut names::SourceOptions,
    ) -> Result<Option<names::LibraryIdentity>, Failure> {
        let Self {
            crate_name,
            source_core,
            source_client,
            source_profile,
            ..
        } = self;
        let library = self.library;
        let mut disambiguator = self.disambiguator.as_deref();
        let crate_view = self.supports_identity(mode);
        if crate_name.is_some() && !crate_view {
            return Err(Failure::Usage(
                "--crate-name requires --emit-expanded-crate",
            ));
        }
        let identity = crate_name
            .as_deref()
            .zip(disambiguator)
            .map(|(name, disambiguator)| Box::new(names::CrateIdentity::new(name, disambiguator)));
        let source_core = if let Some(identity) = source_core {
            let Some((name, discriminator)) = identity.split_once('@') else {
                return Err(Failure::Usage("invalid source core identity"));
            };
            if !crate_view
                || library && !matches!(mode, Mode::LowIr(_))
                || crate_name.as_deref() != Some(name)
                || disambiguator != Some(discriminator)
                || names::LibraryIdentity::new(name, discriminator).is_none()
            {
                return Err(Failure::Usage(
                    "crate inspection requires a matching source core identity",
                ));
            }
            if !library && !has_guests {
                disambiguator = None;
            }
            true
        } else {
            false
        };
        let lowir = matches!(mode, Mode::LowIr(_));
        if source_client.is_some() && (source_core || !lowir) {
            return Err(Failure::Usage(
                "source clients require LowIR and a separate provider",
            ));
        }
        Self::validate_source_profile(source_profile.as_deref(), source_core, lowir)?;
        if source_client.is_some() && !library {
            let valid =
                crate_name
                    .as_deref()
                    .zip(disambiguator)
                    .is_some_and(|(name, disambiguator)| {
                        names::LibraryIdentity::new(name, disambiguator).is_some()
                    });
            if !valid {
                return Err(Failure::Usage(
                    "source client programs require a crate identity",
                ));
            }
            disambiguator = None;
        }
        let sysroot = if source_core {
            names::Sysroot::Provider
        } else if let Some(provider) = source_client {
            names::Sysroot::Client(provider.clone())
        } else {
            names::Sysroot::Bootstrap
        };
        let library_identity = match (library || has_guests, disambiguator) {
            (object, Some(value)) if lowir || object && interface => Some(
                names::LibraryIdentity::new(crate_name.as_deref().unwrap_or_default(), value)
                    .ok_or(Failure::Usage("invalid LowIR library identity"))?,
            ),
            (false, None) => None,
            _ => {
                return Err(Failure::Usage(
                    "LowIR library output requires a crate identity",
                ));
            }
        };
        options.identity = identity;
        options.sysroot = sysroot;
        options.inspection.types = matches!(mode, Mode::Types(_));
        options.inspection.headers = source_core && matches!(mode, Mode::Constants(_));
        Self::configure_bodies(source_profile.as_deref(), options);
        Ok(library_identity)
    }

    fn configure_bodies(profile: Option<&str>, options: &mut names::SourceOptions) {
        options.bodies.portable = matches!(
            profile,
            Some(
                "module-bodies-v13"
                    | "module-body-operations-v14"
                    | "bootstrap-bodies-v15"
                    | "module-generated-bodies-v16"
            )
        );
        options.layout.pointer_abi = matches!(
            profile,
            Some("module-body-operations-v14" | "module-generated-bodies-v16")
        );
        options.bodies.generated = profile == Some("module-generated-bodies-v16");
        options.bodies.resumable = options.bodies.generated;
        options.bodies.provided_methods = profile == Some("provided-contracts-v1");
    }

    /// The original unprofiled source-core transport only declares Rust 2024.
    /// Ordinary mixed-edition libraries and whole-source graphs are separate.
    pub(super) fn validate_export_edition(&self, edition: super::Edition) -> Result<(), Failure> {
        if self.source_core.is_some()
            && self.source_profile.is_none()
            && edition != super::Edition::E2024
        {
            return Err(Failure::Metadata(
                "source export requires defining Rust2024 edition".into(),
            ));
        }
        Ok(())
    }

    fn validate_source_profile(
        profile: Option<&str>,
        source_core: bool,
        lowir: bool,
    ) -> Result<(), Failure> {
        if let Some(profile) = profile {
            let recognized = if source_core {
                matches!(
                    profile,
                    "module-bodies-v13"
                        | "module-body-operations-v14"
                        | "module-generated-bodies-v16"
                        | "provided-contracts-v1"
                )
            } else {
                profile == "bootstrap-bodies-v15"
            };
            if !lowir || !recognized {
                return Err(Failure::Usage(
                    "invalid LowIR source profile for the selected sysroot",
                ));
            }
        }
        Ok(())
    }
}
