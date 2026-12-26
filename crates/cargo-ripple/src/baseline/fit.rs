//! Whether a baseline fits the requested suite. Every command that reads one asks here.

use std::fmt;
use std::path::{Path, PathBuf};

use super::store::DEFAULT_PATH;
use super::{Context, ContextError, CurrentInputs, Mismatch};
use crate::config::{ConfigError, Workspace};
use crate::items::workspace::{PathBase, PathBaseMismatch, SnapshotError};
use crate::nextest::Nextest;

/// Where the baseline of a request is.
pub(crate) struct Place {
    pub file: PathBuf,
    /// Only the usual place takes a call to Cargo to find.
    workspace: Option<Workspace>,
}

/// The request and the checkout as they are now, beside what a baseline recorded.
pub(crate) struct Fit {
    pub workspace: Workspace,
    pub base: PathBase,
    pub inputs: CurrentInputs,
    /// `None` if the baseline fits.
    pub differences: Option<Differences>,
}

/// Why a baseline does not fit. At least one of the two holds something.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Differences {
    pub path_base: Option<PathBaseMismatch>,
    pub inputs: Vec<Mismatch>,
}

/// The current state is unknown. It never stands for a baseline that fits or does not.
#[derive(Debug)]
pub enum FitError {
    Workspace(ConfigError),
    Checkout(SnapshotError),
    Context(ContextError),
}

impl Place {
    /// `path`, or the usual place in the workspace that `nextest` tests.
    pub fn find(nextest: &Nextest, path: Option<&Path>) -> Result<Self, FitError> {
        if let Some(path) = path {
            return Ok(Self {
                file: nextest.working_directory.join(path),
                workspace: None,
            });
        }
        let workspace = Workspace::read(nextest).map_err(FitError::Workspace)?;
        Ok(Self {
            file: workspace.root.join(DEFAULT_PATH),
            workspace: Some(workspace),
        })
    }

    /// A place that the caller found in this workspace.
    pub fn known(file: PathBuf, workspace: Workspace) -> Self {
        Self {
            file,
            workspace: Some(workspace),
        }
    }

    /// Compare the path base and the context of the baseline found here with the current ones.
    // @mara implements REQ-PATH-BASE
    // @mara implements REQ-CONTEXT
    pub fn check(
        self,
        nextest: &Nextest,
        path_base: &Path,
        context: &Context,
    ) -> Result<Fit, FitError> {
        let workspace = match self.workspace {
            Some(workspace) => workspace,
            None => Workspace::read(nextest).map_err(FitError::Workspace)?,
        };
        let base = PathBase::of(&workspace.root).map_err(FitError::Checkout)?;
        let variables = context.script_variables();
        let inputs = CurrentInputs::read(nextest, &workspace, &base.root, &variables);
        let inputs = inputs.map_err(FitError::Context)?;
        let differences = Differences {
            path_base: (path_base != base.workspace).then(|| PathBaseMismatch {
                before: path_base.into(),
                after: base.workspace.clone(),
            }),
            inputs: context.differences(&inputs.context),
        };
        let fits = differences.path_base.is_none() && differences.inputs.is_empty();
        Ok(Fit {
            workspace,
            base,
            inputs,
            differences: (!fits).then_some(differences),
        })
    }
}

impl FitError {
    /// What the user can do next.
    pub(crate) fn recovery(&self) -> &'static str {
        match self {
            Self::Workspace(_) => "Correct the workspace or its manifest, then try again.",
            Self::Checkout(_) => "Make the checkout readable, then try again.",
            Self::Context(_) => "Correct the named tool or file, then try again.",
        }
    }
}

impl fmt::Display for FitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Workspace(error) => error.fmt(f),
            Self::Checkout(error) => error.fmt(f),
            Self::Context(error) => write!(f, "cannot find out the current inputs: {error}"),
        }
    }
}

impl std::error::Error for FitError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(match self {
            Self::Workspace(error) => error,
            Self::Checkout(error) => error,
            Self::Context(error) => error,
        })
    }
}
