//! Packaged apps' startup tasks (15 §3). Windows keeps each task's state in
//! the user's class hive, `State` under
//! `Local Settings\…\AppModel\SystemAppData\<family>\<task>`:
//! 0 off, 1 turned off by the user, 2 on, 3 off by policy, 4 on by policy.
//! Settings and Task Manager write 1 and 2; so do we.

use windows::core::HSTRING;
use windows::Foundation::Uri;
use windows::Management::Deployment::PackageManager;
use windows::Win32::System::Registry::HKEY_USERS;

use crate::profile::{failed, ProbeResult};
use crate::sys::registry::{self, RegValue};

const SYSTEM_APP_DATA: &str =
    r"Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData";

pub(crate) const DISABLED_BY_USER: u32 = 1;
pub(crate) const ENABLED: u32 = 2;

/// Whether a `State` means the task runs at sign-in.
pub(crate) fn runs(state: u32) -> bool {
    matches!(state, 2 | 4)
}

/// Policy states cannot be changed by the user.
pub(crate) fn by_policy(state: u32) -> bool {
    matches!(state, 3 | 4)
}

pub(crate) fn task_key(sid: &str, family: &str, task: &str) -> String {
    format!(r"{sid}_Classes\{SYSTEM_APP_DATA}\{family}\{task}")
}

/// One startup task of an installed package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Task {
    pub(crate) family: String,
    pub(crate) task: String,
    pub(crate) state: u32,
    pub(crate) name: String,
    pub(crate) publisher: Option<String>,
    /// Where the package is installed; its processes run from there.
    pub(crate) folder: Option<String>,
    /// The package's logo file.
    pub(crate) logo: Option<String>,
}

pub(crate) fn state(sid: &str, family: &str, task: &str) -> ProbeResult<Option<u32>> {
    registry::read_dword(HKEY_USERS, &task_key(sid, family, task), "State")
}

pub(crate) fn set_state(
    sid: &str,
    family: &str,
    task: &str,
    state: u32,
) -> windows::core::Result<()> {
    registry::set_value(
        HKEY_USERS,
        &task_key(sid, family, task),
        "State",
        &RegValue::Dword(state),
    )
}

struct Package {
    name: String,
    publisher: Option<String>,
    folder: Option<String>,
    logo: Option<String>,
}

fn text(value: windows::core::Result<HSTRING>) -> Option<String> {
    value
        .ok()
        .map(|s| s.to_string())
        .and_then(|s| crate::sys::clean(&s))
}

/// A `file:///C:/…` URI as a path; Windows resolves the logo's scale.
fn file_path(uri: &Uri) -> Option<String> {
    let path = text(Uri::UnescapeComponent(&uri.AbsoluteUri().ok()?))?;
    let path = path.strip_prefix("file:///")?;
    Some(path.replace('/', "\\"))
}

/// The installed package of `family` for `sid`, or `None` when it is gone
/// and only its old registration is left.
fn package(manager: &PackageManager, sid: &str, family: &str) -> ProbeResult<Option<Package>> {
    let packages = manager.FindPackagesByUserSecurityIdPackageFamilyName(
        &HSTRING::from(sid),
        &HSTRING::from(family),
    )?;
    let Some(package) = packages.into_iter().next() else {
        return Ok(None);
    };
    let name = text(package.DisplayName())
        .filter(|name| !name.starts_with("ms-resource:"))
        .or_else(|| package.Id().ok().and_then(|id| text(id.Name())))
        .ok_or_else(|| failed("the package has no name"))?;
    Ok(Some(Package {
        name,
        publisher: text(package.PublisherDisplayName()),
        folder: text(package.InstalledPath()),
        logo: package.Logo().ok().as_ref().and_then(file_path),
    }))
}

/// Every startup task Windows keeps a state for, of packages still
/// installed for `sid`, sorted by family and task.
pub(crate) fn list(sid: &str) -> ProbeResult<Vec<Task>> {
    let root = format!(r"{sid}_Classes\{SYSTEM_APP_DATA}");
    let Some(families) = registry::subkeys(HKEY_USERS, &root)? else {
        return Ok(Vec::new());
    };
    let manager = PackageManager::new()?;
    let mut tasks = Vec::new();
    for family in families {
        let tasks_here: Vec<(String, u32)> =
            registry::subkeys(HKEY_USERS, &format!(r"{root}\{family}"))
                .unwrap_or_else(|reason| {
                    log::warn!("autostart: tasks of {family} could not be read: {reason}");
                    None
                })
                .unwrap_or_default()
                .into_iter()
                .filter_map(|task| match state(sid, &family, &task) {
                    Ok(Some(state)) => Some((task, state)),
                    Ok(None) => None,
                    Err(reason) => {
                        log::warn!("autostart: {family}\\{task} could not be read: {reason}");
                        None
                    }
                })
                .collect();
        if tasks_here.is_empty() {
            continue;
        }
        let package = match package(&manager, sid, &family) {
            Ok(Some(package)) => package,
            Ok(None) => continue,
            Err(reason) => {
                log::warn!("autostart: package {family} could not be read: {reason}");
                continue;
            }
        };
        for (task, state) in tasks_here {
            tasks.push(Task {
                family: family.clone(),
                task,
                state,
                name: package.name.clone(),
                publisher: package.publisher.clone(),
                folder: package.folder.clone(),
                logo: package.logo.clone(),
            });
        }
    }
    tasks.sort_by(|a, b| (&a.family, &a.task).cmp(&(&b.family, &b.task)));
    Ok(tasks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_states_mean_what_windows_documents() {
        assert!(!runs(0));
        assert!(!runs(DISABLED_BY_USER));
        assert!(runs(ENABLED));
        assert!(!runs(3));
        assert!(runs(4));
        assert!(by_policy(3) && by_policy(4));
        assert!(!by_policy(0) && !by_policy(1) && !by_policy(2));
    }

    #[test]
    fn the_task_key_is_in_the_users_class_hive() {
        assert_eq!(
            task_key("S-1-5-21-1", "A.B_x", "T"),
            r"S-1-5-21-1_Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData\A.B_x\T"
        );
    }
}
