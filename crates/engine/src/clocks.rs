//! Keeps an overclock standing. Windows drops clock offsets at every
//! restart, so a task runs the app without a window at sign-in to set them
//! again. The same task runs when the graphics driver crashes: after a
//! driver crash, or when the PC went down hard, the overclock is turned
//! off instead and stays off until the user chooses it again.

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::apply::{checked, log_error, owned_by_item, ownership, ApplyError};
use crate::catalog::{Catalog, OpValue, Operation, Target};
use crate::profile::ProbeResult;
use crate::reboot::Refusal;
use crate::run::{OpSnapshot, RunState, UndoRecord, UndoStatus};
use crate::store::Store;
use crate::sys::eventlog::{self, Direction};
use crate::sys::nvml::Nvml;

pub use crate::reboot::WindowsKeeper;

/// Kernel-Power 41: Windows started without having shut down. Display 4101
/// and nvlddmkm 153: the graphics driver stopped responding and was reset.
pub(crate) const CRASHES: &str = "*[System[(Provider[@Name='Microsoft-Windows-Kernel-Power'] and EventID=41) or (Provider[@Name='Display'] and EventID=4101) or (Provider[@Name='nvlddmkm'] and EventID=153)]]";

/// Reads and sets the clock offset a target names.
pub trait Clocks {
    /// `None` when the card is gone.
    fn get(&mut self, target: &Target) -> Result<Option<i32>, String>;
    fn set(&mut self, target: &Target, mhz: i32) -> Result<(), String>;
}

/// Whether the PC or the graphics driver has crashed.
pub trait Crashes {
    fn since(&mut self, at: OffsetDateTime) -> ProbeResult<bool>;
}

/// The task that runs `restore` at sign-in and after a driver crash.
pub trait Keeper {
    fn keep(&mut self) -> Result<(), Refusal>;
    /// `false` when there was none.
    fn remove(&mut self) -> Result<bool, String>;
}

/// What `restore` did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Restored {
    /// The app owns no overclock, or an interrupted run waits for cleanup.
    Nothing,
    /// The offsets stand; `set` of them had to be written again.
    Standing { set: usize },
    /// There was a crash since they were set. These are off now.
    TurnedOff { tweaks: Vec<String> },
}

/// Kept in `clocks.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ClockState {
    /// Taken just before the offsets were last set, so a crash while they
    /// are written counts.
    #[serde(default, with = "time::serde::rfc3339::option")]
    pub set_at: Option<OffsetDateTime>,
    /// Turned off after a crash, and not shown to the user yet.
    #[serde(default)]
    pub turned_off: Vec<String>,
}

struct Owned {
    run: usize,
    tweak: String,
    taken_at: OffsetDateTime,
    ops: Vec<usize>,
    snaps: Vec<OpSnapshot>,
}

fn owned_clocks(runs: &[crate::run::Run], catalog: &Catalog) -> Vec<Owned> {
    let owners = ownership(runs);
    let mut found = Vec::new();
    for (r, run) in runs.iter().enumerate() {
        for (i, ops) in owned_by_item(&owners, r) {
            let item = &run.items[i];
            let (Some(tweak), Some(snapshot)) = (catalog.get(&item.tweak), &item.snapshot) else {
                continue;
            };
            let (ops, snaps): (Vec<usize>, Vec<OpSnapshot>) = ops
                .iter()
                .filter_map(|&o| snapshot.ops.get(o).map(|snap| (o, snap.clone())))
                .filter(|(_, snap)| {
                    tweak
                        .ops
                        .get(snap.op)
                        .is_some_and(Operation::resets_at_restart)
                })
                .unzip();
            if snaps.is_empty() {
                continue;
            }
            // 05 §11: a run file only names the card; the rest must be ours.
            if let Err(error) = checked(tweak, &snaps) {
                log_error(&item.tweak, &error);
                continue;
            }
            found.push(Owned {
                run: r,
                tweak: item.tweak.clone(),
                taken_at: snapshot.taken_at,
                ops,
                snaps,
            });
        }
    }
    found
}

fn failed(message: String) -> ApplyError {
    ApplyError::Clocks { message }
}

/// The offset a snapshot wrote, when it is one the catalogue may write.
fn written(snap: &OpSnapshot) -> Option<i32> {
    match (&snap.written, &snap.target) {
        (OpValue::Megahertz(mhz), Target::GpuClock { domain, .. })
            if domain.steps().contains(mhz) =>
        {
            Some(*mhz)
        }
        _ => None,
    }
}

/// Sets the offsets the app owns again where Windows dropped them, or turns
/// them off when there was a crash since they were set. An offset someone
/// else set since is left alone. When the event log cannot be read nothing
/// is set.
pub fn restore(
    store: &Store,
    catalog: &Catalog,
    clocks: &mut impl Clocks,
    crashes: &mut impl Crashes,
) -> Result<Restored, ApplyError> {
    let _lock = store.lock()?;
    let mut runs = store.runs()?;
    if runs.iter().any(|run| run.state == RunState::Applying) {
        return Ok(Restored::Nothing);
    }
    let owned = owned_clocks(&runs, catalog);
    let Some(newest) = owned.iter().map(|o| o.taken_at).max() else {
        return Ok(Restored::Nothing);
    };
    let mut state = store.clock_state()?;
    let since = state.set_at.map_or(newest, |at| at.max(newest));
    let now = OffsetDateTime::now_utc();
    let crashed = crashes
        .since(since)
        .map_err(|reason| failed(format!("whether the PC crashed cannot be read: {reason}")))?;

    if !crashed {
        let mut missing = Vec::new();
        for snap in owned.iter().flat_map(|o| &o.snaps) {
            let Some(mhz) = written(snap) else {
                continue;
            };
            if clocks.get(&snap.target).map_err(failed)? == Some(0) {
                missing.push((&snap.target, mhz));
            }
        }
        if !missing.is_empty() {
            // On disk first: if setting them brings the PC down, the next
            // start turns them off.
            state.set_at = Some(now);
            store.save_clock_state(&state)?;
        }
        for (target, mhz) in &missing {
            clocks.set(target, *mhz).map_err(failed)?;
        }
        return Ok(Restored::Standing { set: missing.len() });
    }

    let mut tweaks = Vec::new();
    for item in owned {
        for snap in &item.snaps {
            let now = clocks.get(&snap.target).map_err(failed)?;
            if now.is_some() && now == written(snap) {
                clocks.set(&snap.target, 0).map_err(failed)?;
            }
        }
        log::warn!("clocks: {} is off after a crash", item.tweak);
        let run = &mut runs[item.run];
        run.undo.push(UndoRecord {
            at: now,
            tweak: item.tweak.clone(),
            status: UndoStatus::Restored,
            released: item.ops,
            error: None,
            after_crash: true,
        });
        store.save_run(run)?;
        tweaks.push(item.tweak);
    }
    // It stays off until the user turns it on again.
    let mut prefs = store.preferences()?;
    for tweak in &tweaks {
        prefs.set(catalog, tweak, true);
    }
    store.save_preferences(&prefs)?;
    state.turned_off.extend(tweaks.iter().cloned());
    store.save_clock_state(&state)?;
    Ok(Restored::TurnedOff { tweaks })
}

/// Creates the task while the app owns an overclock, removes it otherwise.
/// Call after every apply and undo.
pub fn keep(store: &Store, catalog: &Catalog, keeper: &mut impl Keeper) -> Result<(), ApplyError> {
    if owned_clocks(&store.runs()?, catalog).is_empty() {
        keeper.remove().map(|_| ()).map_err(failed)
    } else {
        keeper
            .keep()
            .map_err(|refusal| failed(format!("{:?}: {}", refusal.state, refusal.detail)))
    }
}

/// What a crash turned off since the user was last told, once.
pub fn take_turned_off(store: &Store) -> Result<Vec<String>, ApplyError> {
    let _lock = store.lock()?;
    let mut state = store.clock_state()?;
    let tweaks = std::mem::take(&mut state.turned_off);
    if !tweaks.is_empty() {
        store.save_clock_state(&state)?;
    }
    Ok(tweaks)
}

/// This machine's NVIDIA cards.
#[derive(Debug, Default)]
pub struct WindowsClocks;

impl WindowsClocks {
    fn with<T>(
        target: &Target,
        run: impl FnOnce(Option<Nvml>, &str, crate::catalog::ops::ClockDomain) -> Result<T, String>,
    ) -> Result<T, String> {
        let Target::GpuClock { uuid, domain, .. } = target else {
            return Err("not a graphics card clock".into());
        };
        run(Nvml::open().map_err(|e| e.to_string())?, uuid, *domain)
    }
}

impl Clocks for WindowsClocks {
    fn get(&mut self, target: &Target) -> Result<Option<i32>, String> {
        Self::with(target, |nvml, uuid, domain| match nvml {
            Some(nvml) => nvml.get(uuid, domain).map_err(|e| e.to_string()),
            None => Ok(None),
        })
    }

    fn set(&mut self, target: &Target, mhz: i32) -> Result<(), String> {
        Self::with(target, |nvml, uuid, domain| {
            let set = match nvml {
                Some(nvml) => nvml.set(uuid, domain, mhz).map_err(|e| e.to_string())?,
                None => false,
            };
            set.then_some(())
                .ok_or_else(|| "the card is gone".to_owned())
        })
    }
}

/// This machine's event log.
#[derive(Debug, Default)]
pub struct WindowsCrashes;

impl Crashes for WindowsCrashes {
    fn since(&mut self, at: OffsetDateTime) -> ProbeResult<bool> {
        let mut crashed = false;
        eventlog::query(
            "System",
            CRASHES,
            Direction::Newest,
            &["Event/System/TimeCreated/@SystemTime"],
            |values| {
                crashed = crate::measure::boot::time_at(values, 0).is_some_and(|t| t > at);
                false
            },
        )?;
        Ok(crashed)
    }
}

#[cfg(test)]
mod tests;
