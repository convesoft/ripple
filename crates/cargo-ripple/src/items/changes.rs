//! Conservative comparison of two versions of a Rust file.

use std::collections::{BTreeMap, BTreeSet};

use super::ItemId;
use super::rust::{Function, Positions, Reach, RustItems, RustSource};

/// How the functions of one file differ. An ID appears in at most one of the first four sets.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct SourceChanges {
    pub changed: BTreeSet<ItemId>,
    pub removed: BTreeSet<ItemId>,
    pub added: BTreeSet<ItemId>,
    /// The definitions behind a shared ID differ, and no single one can be named.
    pub ambiguous: BTreeSet<ItemId>,
    /// Effects that the coverage of the functions above may miss.
    pub uncertain: BTreeSet<Uncertainty>,
}

// @mara implements REQ-UNCERTAIN-CHANGES
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Uncertainty {
    /// The content differs and at least one version does not parse.
    Unparsed,
    /// Code outside every function differs.
    OutsideFunctions,
    /// Unchanged code can resolve a name or a method to this new function, even if it is a
    /// test. A test can shadow a helper that its module imports with `use super::*`.
    AddedFunction(ItemId),
    /// This function's visibility, receiver, or conditions differ, so unchanged code that called
    /// something else can now resolve to it.
    Resolution(ItemId),
    /// This function can affect code that never executes it. It differs, or it moved past a macro
    /// definition or in a way that it can observe.
    Reach(ItemId, Reach),
    /// This unchanged function moved past a macro definition.
    MacroScope(ItemId),
    /// Unchanged code moved and can observe its position. Without an ID, it lies outside every
    /// function.
    Position {
        item: Option<ItemId>,
        evidence: PositionEvidence,
    },
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum PositionEvidence {
    /// The code invokes `line!()` or `column!()`.
    Explicit,
    /// The code uses a macro that Ripple does not know. The macro may ignore its position.
    UnknownMacro,
}

impl SourceChanges {
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Compare two versions of the file at one path. `None` means that the file is absent.
    // @mara implements REQ-ITEM-CHANGES
    pub fn between(before: Option<&RustSource>, after: Option<&RustSource>) -> Self {
        let mut changes = Self::default();
        if before.map(|source| &source.content) == after.map(|source| &source.content) {
            return changes;
        }
        let (Ok(before), Ok(after)) = (
            before.map(|source| source.items.as_ref()).transpose(),
            after.map(|source| source.items.as_ref()).transpose(),
        ) else {
            changes.uncertain.insert(Uncertainty::Unparsed);
            return changes;
        };

        let same_outside = before.map(|items| &items.outside) == after.map(|items| &items.outside);
        if !same_outside {
            changes.uncertain.insert(Uncertainty::OutsideFunctions);
        } else if let (Some(before), Some(after)) = (before, after) {
            changes.positions(None, &before.outside_positions, &after.outside_positions);
        }
        let before = candidates(before);
        let after = candidates(after);
        for id in before.keys().chain(after.keys()).collect::<BTreeSet<_>>() {
            let old = before.get(id).map_or(&[][..], Vec::as_slice);
            let new = after.get(id).map_or(&[][..], Vec::as_slice);
            // An edit outside the functions already covers a changed owner.
            let same_owners = !same_outside || old.iter().map(context).eq(new.iter().map(context));
            if same_owners && old.iter().map(hash).eq(new.iter().map(hash)) {
                for (old, new) in old.iter().zip(new) {
                    changes.positions(Some(id), &old.positions, &new.positions);
                    // An edit outside the functions already covers a new or removed macro.
                    let rescoped = same_outside && old.macro_scope != new.macro_scope;
                    if rescoped {
                        changes
                            .uncertain
                            .insert(Uncertainty::MacroScope((*id).clone()));
                    }
                    // Unchanged code that runs during compilation can pass its new position to
                    // code that never executes it. An attribute macro or a local declaration
                    // stays with the tests that ran the function, or every line shift above a
                    // function with an attribute would select the whole package.
                    let moved = rescoped || old.positions != new.positions;
                    let compiled = [old, new]
                        .iter()
                        .any(|function| function.reach.contains(&Reach::CompileTime));
                    if moved && compiled {
                        let reach = Uncertainty::Reach((*id).clone(), Reach::CompileTime);
                        changes.uncertain.insert(reach);
                    }
                }
            } else {
                changes.difference(id, old, new);
            }
        }
        changes
    }

    fn difference(&mut self, id: &ItemId, old: &[&Function], new: &[&Function]) {
        let set = match (old.len(), new.len()) {
            (1, 1) => &mut self.changed,
            (_, 0) => &mut self.removed,
            (0, _) => &mut self.added,
            _ => &mut self.ambiguous,
        };
        set.insert(id.clone());
        self.reach(id, old);
        self.reach(id, new);
        if new.len() > old.len() {
            self.uncertain
                .insert(Uncertainty::AddedFunction(id.clone()));
        } else if new
            .iter()
            .any(|new| old.iter().all(|old| old.resolution != new.resolution))
        {
            self.uncertain.insert(Uncertainty::Resolution(id.clone()));
        }
    }

    fn reach(&mut self, id: &ItemId, versions: &[&Function]) {
        let reach = versions.iter().flat_map(|function| &function.reach);
        self.uncertain
            .extend(reach.map(|reach| Uncertainty::Reach(id.clone(), *reach)));
    }

    fn positions(&mut self, item: Option<&ItemId>, old: &Positions, new: &Positions) {
        for (old, new, evidence) in [
            (&old.explicit, &new.explicit, PositionEvidence::Explicit),
            (&old.opaque, &new.opaque, PositionEvidence::UnknownMacro),
        ] {
            if old != new {
                self.uncertain.insert(Uncertainty::Position {
                    item: item.cloned(),
                    evidence,
                });
            }
        }
    }
}

fn hash<'a>(function: &&'a Function) -> &'a [u8] {
    function.item.hash.as_bytes()
}

fn context<'a>(function: &&'a Function) -> &'a [u8] {
    function.context.as_bytes()
}

/// Definitions that share an ID, ordered by owner and content so that reordering them is no change.
fn candidates(items: Option<&RustItems>) -> BTreeMap<&ItemId, Vec<&Function>> {
    let mut candidates = BTreeMap::<_, Vec<_>>::new();
    for function in items.into_iter().flat_map(|items| &items.functions) {
        candidates
            .entry(&function.item.id)
            .or_default()
            .push(function);
    }
    for functions in candidates.values_mut() {
        functions.sort_by_key(|function| (context(function), hash(function)));
    }
    candidates
}
