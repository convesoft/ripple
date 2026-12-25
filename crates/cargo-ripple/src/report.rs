//! The one result of every command, and the exit status that follows from it.
//!
//! A command implements [`Content`] for its own fields and returns a [`Report`]. The binary
//! prints the report and exits with [`Outcome::exit_status`].

use std::fmt;

use serde::ser::{Error as _, SerializeMap};
use serde::{Serialize, Serializer};

/// The version of the exit status contract, which [`Outcome::exit_status`] implements.
pub const EXIT_STATUS_VERSION: u32 = 1;

/// The fields that every report shares.
const SHARED_FIELDS: [&str; 4] = ["report", "version", "outcome", "failure"];

/// The fields that only one report has. Its [`Display`](fmt::Display) form is for people.
///
/// The fields must serialize as an object. A report whose own fields
/// include `report`, `version`, `outcome`, or `failure` does not serialize.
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
    /// The command did not look, or could not read the file.
    Unverified,
}

/// One versioned result. The outcome always agrees with the presence of a failure.
#[derive(Clone, Debug)]
pub struct Report<C> {
    report: &'static str,
    version: u32,
    outcome: Outcome,
    failure: Option<Failure>,
    content: Option<C>,
}

/// The shared fields come first, then the report's own. The own fields are read once and the
/// same values are checked and written, so a repeated name cannot reach the output and let a
/// parser take the wrong value.
// @mara implements ADR-RESULT-OUTCOME
impl<C: Serialize> Serialize for Report<C> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let own = match &self.content {
            None => serde_json::Map::new(),
            Some(content) => match serde_json::to_value(content).map_err(S::Error::custom)? {
                serde_json::Value::Object(fields) => fields,
                _ => return Err(S::Error::custom("the report's own fields are no object")),
            },
        };
        if let Some(name) = SHARED_FIELDS.iter().find(|name| own.contains_key(**name)) {
            return Err(S::Error::custom(format!(
                "the report's own fields repeat the shared field `{name}`"
            )));
        }
        let mut object = serializer.serialize_map(None)?;
        object.serialize_entry("report", self.report)?;
        object.serialize_entry("version", &self.version)?;
        object.serialize_entry("outcome", &self.outcome)?;
        if let Some(failure) = &self.failure {
            object.serialize_entry("failure", failure)?;
        }
        for (name, value) in &own {
            object.serialize_entry(name, value)?;
        }
        object.end()
    }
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

/// A few names for people. The JSON result holds all of them.
pub(crate) fn listed(names: impl IntoIterator<Item = impl fmt::Display>) -> String {
    const SHOWN: usize = 10;
    let names: Vec<_> = names.into_iter().map(|name| name.to_string()).collect();
    let mut text = names[..names.len().min(SHOWN)].join(", ");
    if names.len() > SHOWN {
        text += &format!(" and {} more", names.len() - SHOWN);
    }
    text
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
mod samples;

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::collections::BTreeMap;
    use std::fmt;

    use serde::{Serialize, Serializer};
    use serde_json::Value;

    use super::{Content, FailureCode, Outcome, Report, SHARED_FIELDS, Usage};

    #[derive(Serialize)]
    struct Probe(BTreeMap<&'static str, &'static str>);

    impl Content for Probe {
        const NAME: &'static str = "probe";
        const VERSION: u32 = 1;
    }

    impl fmt::Display for Probe {
        fn fmt(&self, _: &mut fmt::Formatter<'_>) -> fmt::Result {
            Ok(())
        }
    }

    // @mara verifies ADR-RESULT-OUTCOME
    // @mara verifies REQ-JSON
    #[test]
    fn content_cannot_repeat_a_shared_field() {
        let report = |field| Report::success(Probe(BTreeMap::from([(field, "error")])));
        for field in SHARED_FIELDS {
            let error = serde_json::to_string(&report(field)).unwrap_err();
            assert!(error.to_string().contains(field), "{error}");
        }
        let result = serde_json::to_value(report("own")).unwrap();
        assert_eq!(result["outcome"], "success");
        assert_eq!(result["own"], "error");

        // A failure without content has every shared field and no other.
        let failed = Usage::invalid(String::new(), String::new());
        let Value::Object(fields) = serde_json::to_value(failed).unwrap() else {
            panic!("a report is an object");
        };
        let mut shared = SHARED_FIELDS;
        shared.sort_unstable();
        assert!(fields.keys().eq(shared), "{fields:?}");
    }

    /// Its fields differ each time they are read.
    struct Changing(Cell<u32>);

    impl Serialize for Changing {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            let read = self.0.replace(self.0.get() + 1);
            let name = if read == 0 { "own" } else { "outcome" };
            BTreeMap::from([(name, "error")]).serialize(serializer)
        }
    }

    #[derive(Serialize)]
    #[serde(rename_all = "lowercase")]
    enum Bare {
        Outcome,
    }

    macro_rules! content {
        ($($name:ident),*) => {$(
            impl Content for $name {
                const NAME: &'static str = "probe";
                const VERSION: u32 = 1;
            }

            impl fmt::Display for $name {
                fn fmt(&self, _: &mut fmt::Formatter<'_>) -> fmt::Result {
                    Ok(())
                }
            }
        )*};
    }
    content!(Changing, Bare);

    // @mara verifies ADR-RESULT-OUTCOME
    #[test]
    fn the_fields_that_were_checked_are_the_fields_that_are_written() {
        let text = serde_json::to_string(&Report::success(Changing(Cell::new(0)))).unwrap();
        assert_eq!(text.matches("\"outcome\"").count(), 1, "{text}");
        assert!(text.contains(r#""outcome":"success""#), "{text}");
        assert!(text.contains(r#""own":"error""#), "{text}");

        // A value that is no object has no fields to add.
        let error = serde_json::to_string(&Report::success(Bare::Outcome)).unwrap_err();
        assert!(error.to_string().contains("no object"), "{error}");
    }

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
