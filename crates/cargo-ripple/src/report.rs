//! The one result of every command, and the exit status that follows from it.
//!
//! A command implements [`Content`] for its own fields and returns a [`Report`]. The binary
//! prints the report and exits with [`Outcome::exit_status`].

use std::fmt;

use serde::{Serialize, Serializer};

/// The version of the exit status contract, which [`Outcome::exit_status`] implements.
pub const EXIT_STATUS_VERSION: u32 = 1;

/// The fields that only one report has. Its [`Display`](fmt::Display) form is for people.
///
/// The fields must serialize as an object without the names that [`Report`] uses.
pub trait Content: fmt::Display + Serialize {
    const NAME: &'static str;
    /// Covers every field of the object, including those of [`Report`].
    const VERSION: u32;
}

/// What a caller can act on.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Outcome {
    Success,
    /// A failure or refusal.
    Failed(FailureCode),
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum FailureCode {
    /// Ripple cannot parse the arguments.
    InvalidRequest,
    /// A tool, configuration, or storage error prevented completion.
    Error,
    /// Collection refused to write.
    Refused,
    /// Tests failed during a run or collection.
    TestsFailed,
    /// `select` could not establish a safe selection.
    NoSafeSelection,
}

impl Outcome {
    /// The stable code in the report.
    // @mara implements ADR-RESULT-OUTCOME
    pub fn code(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Failed(FailureCode::InvalidRequest) => "invalid-request",
            Self::Failed(FailureCode::Error) => "error",
            Self::Failed(FailureCode::Refused) => "refused",
            Self::Failed(FailureCode::TestsFailed) => "tests-failed",
            Self::Failed(FailureCode::NoSafeSelection) => "no-safe-selection",
        }
    }

    // @mara implements REQ-EXIT-STATUS
    pub fn exit_status(self) -> u8 {
        match self {
            Self::Success => 0,
            Self::Failed(FailureCode::InvalidRequest | FailureCode::Error) => 1,
            Self::Failed(FailureCode::Refused) => 2,
            Self::Failed(FailureCode::TestsFailed) => 3,
            Self::Failed(FailureCode::NoSafeSelection) => 4,
        }
    }
}

impl Serialize for Outcome {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.code())
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Failure {
    /// Serialized as the report's `outcome`.
    #[serde(skip)]
    pub code: FailureCode,
    pub reason: String,
    /// What the caller can do next.
    pub recovery: String,
    pub previous_baseline: PreviousBaseline,
}

/// The state of the baseline that existed before the command.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PreviousBaseline {
    Intact,
    Absent,
    /// The command did not look.
    Unverified,
}

/// One versioned result. The outcome always agrees with the presence of a failure.
#[derive(Clone, Debug, Serialize)]
pub struct Report<C> {
    report: &'static str,
    version: u32,
    outcome: Outcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    failure: Option<Failure>,
    #[serde(flatten)]
    content: Option<C>,
}

// @mara implements REQ-JSON
impl<C: Content> Report<C> {
    pub fn success(content: C) -> Self {
        Self::new(Outcome::Success, None, Some(content))
    }

    /// `content` holds what the command still found out, such as the results of failed tests.
    pub fn failed(failure: Failure, content: Option<C>) -> Self {
        Self::new(Outcome::Failed(failure.code), Some(failure), content)
    }

    fn new(outcome: Outcome, failure: Option<Failure>, content: Option<C>) -> Self {
        Self {
            report: C::NAME,
            version: C::VERSION,
            outcome,
            failure,
            content,
        }
    }

    pub fn outcome(&self) -> Outcome {
        self.outcome
    }

    pub fn failure(&self) -> Option<&Failure> {
        self.failure.as_ref()
    }

    pub fn content(&self) -> Option<&C> {
        self.content.as_ref()
    }
}

/// The report for a request that Ripple cannot parse. It has no fields of its own.
#[derive(Clone, Debug, Serialize)]
pub struct Usage {}

impl Content for Usage {
    const NAME: &'static str = "usage";
    const VERSION: u32 = 1;
}

impl fmt::Display for Usage {
    fn fmt(&self, _: &mut fmt::Formatter<'_>) -> fmt::Result {
        Ok(())
    }
}

impl Usage {
    pub fn invalid(reason: String, recovery: String) -> Report<Self> {
        let failure = Failure {
            code: FailureCode::InvalidRequest,
            reason,
            recovery,
            previous_baseline: PreviousBaseline::Unverified,
        };
        Report::failed(failure, None)
    }
}

#[cfg(test)]
mod tests {
    use super::{FailureCode, Outcome};

    // @mara verifies ADR-RESULT-OUTCOME
    // @mara verifies REQ-EXIT-STATUS
    #[test]
    fn version_1_gives_each_outcome_code_one_exit_status() {
        let contract = [
            (Outcome::Success, "success", 0),
            (
                Outcome::Failed(FailureCode::InvalidRequest),
                "invalid-request",
                1,
            ),
            (Outcome::Failed(FailureCode::Error), "error", 1),
            (Outcome::Failed(FailureCode::Refused), "refused", 2),
            (Outcome::Failed(FailureCode::TestsFailed), "tests-failed", 3),
            (
                Outcome::Failed(FailureCode::NoSafeSelection),
                "no-safe-selection",
                4,
            ),
        ];
        for (outcome, code, status) in contract {
            assert_eq!((outcome.code(), outcome.exit_status()), (code, status));
        }
    }
}
