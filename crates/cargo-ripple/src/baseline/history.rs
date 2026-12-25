//! Where stored revisions stand relative to the current checkout.

use std::path::PathBuf;

use super::Revision;
use crate::items::workspace::{PathBase, SnapshotError, git};

/// The Git checkout that holds the workspace.
#[derive(Clone, Debug)]
pub struct Checkout {
    root: PathBuf,
    /// A shallow clone lacks part of the history without saying which.
    shallow: bool,
    /// `None` before the first commit.
    pub head: Option<Revision>,
}

/// What a commit is to the current revision.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Relation {
    Same,
    /// The current revision contains the commit. A shallow clone cannot count the distance.
    Ancestor {
        distance: Option<u64>,
    },
    /// The commit contains the current revision.
    Descendant {
        distance: Option<u64>,
    },
    /// Each has commits that the other lacks.
    Diverged,
    /// There is no Git checkout, or its history does not tell.
    Unknown,
}

impl Checkout {
    /// `None` without Git.
    pub fn open(base: &PathBase) -> Result<Option<Self>, SnapshotError> {
        if !base.git {
            return Ok(None);
        }
        let shallow = git(&base.root, &["rev-parse", "--is-shallow-repository"])?;
        let head = match git(&base.root, &["rev-parse", "--verify", "HEAD^{commit}"]) {
            Ok(id) => Revision::new(String::from_utf8_lossy(&id).trim()),
            // Before the first commit, Git names the branch but no revision. In a damaged
            // repository it names no branch, or names a revision that it cannot read.
            Err(_)
                if git(&base.root, &["symbolic-ref", "HEAD"])
                    .is_ok_and(|name| name.starts_with(b"refs/heads/"))
                    && git(&base.root, &["rev-parse", "--verify", "HEAD"]).is_err() =>
            {
                None
            }
            Err(error) => return Err(error),
        };
        Ok(Some(Self {
            root: base.root.clone(),
            shallow: shallow.trim_ascii() != b"false",
            head,
        }))
    }

    // @mara implements REQ-STATUS
    pub fn relation(&self, revision: &Revision) -> Relation {
        let Some(head) = &self.head else {
            return Relation::Unknown;
        };
        if head == revision {
            return Relation::Same;
        }
        // The commits on one side only. This fails if the clone lacks the commit.
        let range = format!("{}...{}", revision.as_str(), head.as_str());
        let counts = git(
            &self.root,
            &["rev-list", "--left-right", "--count", &range, "--"],
        );
        let counts = counts.ok().and_then(|output| {
            let (left, right) = std::str::from_utf8(&output).ok()?.trim().split_once('\t')?;
            Some((left.parse().ok()?, right.parse().ok()?))
        });
        let known = |distance| (!self.shallow).then_some(distance);
        match counts {
            // A commit is on its own side unless the other revision contains it. So a zero is
            // true even in a shallow clone, but two other numbers can come from missing history.
            Some((0, right)) => Relation::Ancestor {
                distance: known(right),
            },
            Some((left, 0)) => Relation::Descendant {
                distance: known(left),
            },
            Some(_) if !self.shallow => Relation::Diverged,
            _ => Relation::Unknown,
        }
    }
}
