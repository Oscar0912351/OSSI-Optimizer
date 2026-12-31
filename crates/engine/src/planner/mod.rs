//! The planner (04): scan + catalogue + deselections → Optimized and All
//! in. Pure computation: it reads and writes nothing on the machine, and the
//! same input gives the same plans byte for byte.

mod checklist;
mod revision;

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::{Deserialize, Serialize};

pub use checklist::{findings, Finding};

use crate::catalog::{
    BlockReason, Catalog, Context, Cost, Effect, Evidence, Group, Lifecycle, OpValue, Reboot,
    Target, Tier, Truth, Tweak,
};
use crate::profile::UnknownReason;
use crate::scan::ScanResult;
use crate::state::{TweakState, TweakStatus};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum PlanKind {
    Optimized,
    AllIn,
    /// Everything in All in, and what can cost stability.
    Extreme,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct Plans {
    pub scan_id: String,
    pub catalog_version: u32,
    pub optimized: Plan,
    pub all_in: Plan,
    /// All in changes nothing beyond Optimized; the UI says so instead of
    /// showing two different plans (04 §11).
    pub all_in_adds_nothing: bool,
    pub extreme: Plan,
    /// Extreme has nothing for this PC beyond All in.
    pub extreme_adds_nothing: bool,
    /// Manual findings (02 §5); not part of either plan.
    pub checklist: Vec<Finding>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct Plan {
    pub kind: PlanKind,
    /// Deterministic digest of the scan, catalogue, kind and selected changes.
    #[serde(default)]
    pub revision: String,
    pub items: Vec<PlanItem>,
    pub skipped: Vec<Skipped>,
    pub summary: PlanSummary,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct PlanItem {
    pub tweak: String,
    pub group: Group,
    pub selected: bool,
    /// Off until the user turns it on.
    #[serde(default)]
    pub optional: bool,
    /// Off because this selected tweak takes its place.
    #[serde(default)]
    pub replaced_by: Option<String>,
    pub costs: Vec<Cost>,
    pub reboot: Reboot,
    pub effect: Effect,
    pub evidence: Evidence,
    /// Not locked yet; only in development builds (09 fase 3).
    pub candidate: bool,
    /// Only what is not already as wanted (04 §4).
    pub changes: Vec<Change>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct Change {
    pub target: Target,
    pub current: OpValue,
    pub desired: OpValue,
    /// Set when the change can be deselected on its own, as each startup
    /// app can (04 §9): `<tweak>/<entry>`.
    pub id: Option<String>,
    pub selected: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct Skipped {
    pub tweak: String,
    pub reason: SkipReason,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum SkipReason {
    AlreadySet,
    NotApplicable,
    Unknown(UnknownReason),
    Replaced(String),
    RequiresMissing(String),
    Blocked(BlockReason),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct PlanSummary {
    /// Selected tweaks.
    pub count: u32,
    /// Selected changes, startup apps counted one by one.
    pub changes: u32,
    pub per_cost: BTreeMap<Cost, u32>,
    pub reboot: Reboot,
    /// Always shown by name before confirming (04 §8).
    pub irreversible: Vec<String>,
}

/// Deselections kept for the next run (B27, B33), the same for guest and
/// account. Tweak ids, or `<tweak>/<entry>` for one startup app.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(deny_unknown_fields)]
pub struct Preferences {
    #[serde(default)]
    pub excluded: BTreeSet<String>,
    /// Optional tweaks the user turned on.
    #[serde(default)]
    pub included: BTreeSet<String>,
}

impl Preferences {
    /// Turns one id off or on. An optional tweak is off by default, so what
    /// is remembered is that it is on.
    pub fn set(&mut self, catalog: &Catalog, id: &str, excluded: bool) {
        let optional = catalog.get(id).is_some_and(|t| t.optional);
        match (optional, excluded) {
            (true, true) => self.included.remove(id),
            (true, false) => self.included.insert(id.to_owned()),
            (false, true) => self.excluded.insert(id.to_owned()),
            (false, false) => self.excluded.remove(id),
        };
    }

    /// Every id that is off: deselected, or optional and not turned on.
    fn off(&self, catalog: &Catalog) -> BTreeSet<String> {
        let optional = catalog
            .plannable()
            .filter(|t| t.optional && !self.included.contains(&t.id))
            .map(|t| t.id.clone());
        self.excluded.iter().cloned().chain(optional).collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(tag = "error", rename_all = "snake_case")]
pub enum PlanError {
    /// The UI can only deselect what is in the plan (04 §7).
    #[error("`{id}` is not in the plan")]
    NotInPlan { id: String },
    /// A deselection id is empty, malformed or unknown to the catalogue.
    #[error("`{id}` is not a valid deselection")]
    InvalidExclusion { id: String },
}

/// Validates every id in a batch before mutating `preferences`.
/// Removing an existing deselection is always allowed, even without a scan or
/// when a legacy id is no longer in the catalogue.
pub fn update_excluded(
    preferences: &mut Preferences,
    catalog: &Catalog,
    ids: &[String],
    excluded: bool,
) -> Result<(), PlanError> {
    for id in ids {
        let (tweak, entry) = match id.split_once('/') {
            Some((tweak, entry)) => (tweak, Some(entry)),
            None => (id.as_str(), None),
        };
        let malformed = tweak.is_empty()
            || entry.is_some_and(str::is_empty)
            || id.chars().any(char::is_control);
        if malformed {
            return Err(PlanError::InvalidExclusion { id: id.clone() });
        }
        let known = catalog.get(tweak).is_some();
        let allowed = if excluded {
            known
        } else {
            known || preferences.excluded.contains(id)
        };
        if !allowed {
            return Err(PlanError::InvalidExclusion { id: id.clone() });
        }
    }
    for id in ids {
        preferences.set(catalog, id, excluded);
    }
    Ok(())
}

enum Outcome {
    Item(Vec<Change>),
    Skip(SkipReason),
}

fn in_plan(tweak: &Tweak, kind: PlanKind) -> bool {
    match tweak.tier {
        Tier::Optimized => true,
        Tier::Allin => kind != PlanKind::Optimized,
        Tier::Extreme => kind == PlanKind::Extreme,
    }
}

fn changes(tweak: &Tweak, status: &TweakStatus) -> Vec<Change> {
    status
        .ops
        .iter()
        .filter(|op| !op.matches)
        .map(|op| Change {
            id: match &op.target {
                Target::StartupEntry(entry) => Some(format!("{}/{}", tweak.id, entry.id)),
                _ => None,
            },
            target: op.target.clone(),
            current: op.current.clone(),
            desired: op.desired.clone(),
            selected: true,
        })
        .collect()
}

/// Steps 2 and 3 of 04 §4 for one tweak.
fn first_steps(tweak: &Tweak, status: Option<&TweakStatus>, context: &Context) -> Outcome {
    let Some(status) = status else {
        return Outcome::Skip(SkipReason::Unknown(UnknownReason::Failed(
            "the scan has no state for this tweak".into(),
        )));
    };
    match &status.state {
        TweakState::Applied => return Outcome::Skip(SkipReason::AlreadySet),
        TweakState::NotApplicable => return Outcome::Skip(SkipReason::NotApplicable),
        TweakState::Unknown(reason) => return Outcome::Skip(SkipReason::Unknown(reason.clone())),
        TweakState::NotApplied | TweakState::Partial => {}
    }
    if let Some(blocked) = &tweak.blocked_when {
        match blocked.when.eval(context) {
            Truth::True => return Outcome::Skip(SkipReason::Blocked(blocked.reason)),
            Truth::Unknown(reason) => return Outcome::Skip(SkipReason::Unknown(reason)),
            Truth::False => {}
        }
    }
    Outcome::Item(changes(tweak, status))
}

fn build_plan(
    kind: PlanKind,
    scan: &ScanResult,
    catalog: &Catalog,
    context: &Context,
    excluded: &BTreeSet<String>,
) -> Plan {
    let tweaks: Vec<&Tweak> = catalog.plannable().filter(|t| in_plan(t, kind)).collect();
    let states: HashMap<&str, &TweakStatus> =
        scan.states.iter().map(|s| (s.tweak.as_str(), s)).collect();
    let state_of = |id: &str| states.get(id).copied();
    let mut outcomes: Vec<Outcome> = tweaks
        .iter()
        .map(|t| first_steps(t, state_of(&t.id), context))
        .collect();

    // Step 4: a candidate replaced by another candidate leaves this plan. A
    // tweak that is itself replaced does not replace others.
    let candidates: BTreeSet<&str> = tweaks
        .iter()
        .zip(&outcomes)
        .filter(|(_, o)| matches!(o, Outcome::Item(_)))
        .map(|(t, _)| t.id.as_str())
        .collect();
    let mut replaced_by: HashMap<&str, &str> = HashMap::new();
    for tweak in &tweaks {
        // An optional tweak only takes another's place once it is chosen
        // (`apply_selection`), or when it already stands.
        let takes_over = if tweak.optional {
            state_of(&tweak.id).is_some_and(|s| s.state == TweakState::Applied)
        } else {
            candidates.contains(tweak.id.as_str())
        };
        if takes_over {
            for replaced in &tweak.replaces {
                replaced_by
                    .entry(replaced.as_str())
                    .or_insert(tweak.id.as_str());
            }
        }
    }
    let replacements: Vec<Option<String>> = tweaks
        .iter()
        .zip(&outcomes)
        .map(|(t, o)| match o {
            Outcome::Item(_) => replaced_by.get(t.id.as_str()).and_then(|by| {
                let by = *by;
                (!replaced_by.contains_key(by)).then(|| by.to_owned())
            }),
            Outcome::Skip(_) => None,
        })
        .collect();
    for (outcome, replacement) in outcomes.iter_mut().zip(replacements) {
        if let Some(by) = replacement {
            *outcome = Outcome::Skip(SkipReason::Replaced(by));
        }
    }

    // `requires`: the other tweak must be in the plan or already set.
    loop {
        let present: BTreeSet<&str> = tweaks
            .iter()
            .zip(&outcomes)
            .filter(|(t, o)| {
                matches!(o, Outcome::Item(_))
                    || state_of(&t.id).is_some_and(|s| s.state == TweakState::Applied)
            })
            .map(|(t, _)| t.id.as_str())
            .collect();
        let missing: Vec<(usize, String)> = tweaks
            .iter()
            .zip(&outcomes)
            .enumerate()
            .filter(|(_, (_, o))| matches!(o, Outcome::Item(_)))
            .filter_map(|(i, (t, _))| {
                t.requires
                    .iter()
                    .find(|q| {
                        !present.contains(q.as_str())
                            && !state_of(q).is_some_and(|s| s.state == TweakState::Applied)
                    })
                    .map(|q| (i, q.clone()))
            })
            .collect();
        if missing.is_empty() {
            break;
        }
        for (i, q) in missing {
            outcomes[i] = Outcome::Skip(SkipReason::RequiresMissing(q));
        }
    }

    let mut items = Vec::new();
    let mut skipped = Vec::new();
    for (tweak, outcome) in tweaks.iter().zip(outcomes) {
        match outcome {
            Outcome::Item(changes) => items.push(PlanItem {
                tweak: tweak.id.clone(),
                group: tweak.group,
                selected: true,
                optional: tweak.optional,
                replaced_by: None,
                costs: tweak.costs.clone(),
                reboot: tweak.reboot,
                effect: tweak.effect,
                evidence: tweak.evidence,
                candidate: tweak.lifecycle == Lifecycle::Candidate,
                changes,
            }),
            Outcome::Skip(reason) => skipped.push(Skipped {
                tweak: tweak.id.clone(),
                reason,
            }),
        }
    }
    let mut plan = Plan {
        kind,
        revision: String::new(),
        items,
        skipped,
        summary: PlanSummary::default(),
    };
    apply_selection(&mut plan, &scan.scan_id, catalog.version, catalog, excluded);
    plan
}

/// Marks what is deselected, deselects tweaks whose required tweak is
/// deselected (04 §6), and sums up what stays selected.
fn apply_selection(
    plan: &mut Plan,
    scan_id: &str,
    catalog_version: u32,
    catalog: &Catalog,
    excluded: &BTreeSet<String>,
) {
    for item in &mut plan.items {
        item.selected = !excluded.contains(&item.tweak);
        item.replaced_by = None;
        for change in &mut item.changes {
            change.selected = change.id.as_ref().is_none_or(|id| !excluded.contains(id));
        }
        let selectable = item.changes.iter().filter(|c| c.id.is_some()).count();
        if selectable > 0
            && item
                .changes
                .iter()
                .filter(|c| c.id.is_some() && c.selected)
                .count()
                == 0
        {
            item.selected = false;
        }
    }
    let replaced: Vec<(String, String)> = plan
        .items
        .iter()
        .filter(|i| i.selected && i.optional)
        .filter_map(|i| catalog.get(&i.tweak))
        .flat_map(|t| t.replaces.iter().map(|r| (r.clone(), t.id.clone())))
        .collect();
    for item in &mut plan.items {
        if let Some((_, by)) = replaced.iter().find(|(id, _)| *id == item.tweak) {
            item.selected = false;
            item.replaced_by = Some(by.clone());
        }
    }
    loop {
        let deselected: BTreeSet<String> = plan
            .items
            .iter()
            .filter(|i| !i.selected)
            .map(|i| i.tweak.clone())
            .collect();
        let mut changed = false;
        for item in plan.items.iter_mut().filter(|i| i.selected) {
            let requires = catalog.get(&item.tweak).map(|t| &t.requires);
            if requires.is_some_and(|r| r.iter().any(|q| deselected.contains(q))) {
                item.selected = false;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let mut summary = PlanSummary::default();
    for item in plan.items.iter().filter(|i| i.selected) {
        summary.count += 1;
        summary.changes += item.changes.iter().filter(|c| c.selected).count() as u32;
        for cost in &item.costs {
            *summary.per_cost.entry(*cost).or_default() += 1;
        }
        summary.reboot = summary.reboot.max(item.reboot);
        if item.costs.contains(&Cost::Irreversible) {
            summary.irreversible.push(item.tweak.clone());
        }
    }
    plan.summary = summary;
    plan.revision = revision::compute(scan_id, catalog_version, plan);
}

/// Every plan for a scan (04 §3).
pub fn build_plans(scan: &ScanResult, catalog: &Catalog, prefs: &Preferences) -> Plans {
    let context = Context::new(&scan.profile);
    let off = prefs.off(catalog);
    let build = |kind| build_plan(kind, scan, catalog, &context, &off);
    let optimized = build(PlanKind::Optimized);
    let all_in = build(PlanKind::AllIn);
    let extreme = build(PlanKind::Extreme);
    let ids =
        |plan: &Plan| -> BTreeSet<String> { plan.items.iter().map(|i| i.tweak.clone()).collect() };
    let checklist = checklist_for(scan, &optimized, &all_in);
    Plans {
        scan_id: scan.scan_id.clone(),
        catalog_version: catalog.version,
        all_in_adds_nothing: ids(&optimized) == ids(&all_in),
        extreme_adds_nothing: ids(&all_in) == ids(&extreme),
        optimized,
        all_in,
        extreme,
        checklist,
    }
}

const REFRESH_TWEAK: &str = "display.refresh-rate.max";

fn refresh_is_handled(plan: &Plan) -> bool {
    plan.items.iter().any(|item| item.tweak == REFRESH_TWEAK)
        || plan
            .skipped
            .iter()
            .any(|skip| skip.tweak == REFRESH_TWEAK && skip.reason == SkipReason::AlreadySet)
}

/// Manual findings, minus a refresh-rate line the app itself can set.
fn checklist_for(scan: &ScanResult, optimized: &Plan, all_in: &Plan) -> Vec<Finding> {
    let mut found = findings(&scan.profile);
    if refresh_is_handled(optimized) || refresh_is_handled(all_in) {
        found.retain(|finding| !matches!(finding, Finding::RefreshBelowMax { .. }));
    }
    found
}

/// The plan `apply` would run: the chosen plan with its existing deselections
/// plus any extra `excluded` ids, retaining only what stays selected. Rejects
/// extra ids that are not in the plan (04 §7).
pub fn select(
    plans: &Plans,
    catalog: &Catalog,
    kind: PlanKind,
    excluded: &[String],
) -> Result<Plan, PlanError> {
    let mut plan = match kind {
        PlanKind::Optimized => plans.optimized.clone(),
        PlanKind::AllIn => plans.all_in.clone(),
        PlanKind::Extreme => plans.extreme.clone(),
    };
    let known: BTreeSet<&str> = plan
        .items
        .iter()
        .flat_map(|i| {
            std::iter::once(i.tweak.as_str())
                .chain(i.changes.iter().filter_map(|c| c.id.as_deref()))
        })
        .collect();
    if let Some(id) = excluded.iter().find(|id| !known.contains(id.as_str())) {
        return Err(PlanError::NotInPlan { id: id.clone() });
    }
    let mut combined: BTreeSet<String> = excluded.iter().cloned().collect();
    for item in &plan.items {
        if !item.selected {
            combined.insert(item.tweak.clone());
        }
        for change in &item.changes {
            if let Some(id) = &change.id {
                if !change.selected {
                    combined.insert(id.clone());
                }
            }
        }
    }
    apply_selection(
        &mut plan,
        &plans.scan_id,
        plans.catalog_version,
        catalog,
        &combined,
    );
    plan.items.retain(|i| i.selected);
    for item in &mut plan.items {
        item.changes.retain(|c| c.selected);
    }
    Ok(plan)
}

#[cfg(test)]
mod tests;
