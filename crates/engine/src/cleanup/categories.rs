//! What the Cleanup tab offers (16 §5): Windows' own Disk Cleanup handlers,
//! grouped, and the few folders the engine empties itself.

use serde::{Deserialize, Serialize};

/// What a category costs beyond disk space. A category with a cost is never
/// selected in advance (16 §5, B29).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum CleanupCost {
    /// The user's own deleted files are gone for good.
    DeletesYourFiles,
    /// Each game loads slower and may stutter the first time while shaders
    /// are compiled again.
    ShaderRebuild,
    /// Going back to the previous version of Windows is no longer possible.
    NoWindowsRollback,
    /// Reset this PC has to download Windows.
    ResetDownloads,
    /// A driver can no longer be rolled back.
    NoDriverRollback,
    /// Unused language resources have to be downloaded again.
    LanguageDownload,
    /// Installed updates can no longer be uninstalled.
    UpdatesPermanent,
}

/// A folder the engine empties itself, under a known folder of the user or
/// the machine. Never a path from the UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Base {
    LocalAppData,
    ProgramData,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct OwnRoot {
    pub base: Base,
    pub path: &'static str,
}

/// How a category is cleaned besides its handlers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Extra {
    None,
    /// `DISM /StartComponentCleanup /ResetBase`.
    ResetBase,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Category {
    pub id: &'static str,
    /// Subkeys of `VolumeCaches`.
    pub handlers: &'static [&'static str],
    pub own: &'static [OwnRoot],
    pub extra: Extra,
    pub preselected: bool,
    pub cost: Option<CleanupCost>,
    /// What is removed cannot be had back by any means.
    pub irreversible: bool,
}

const fn safe(id: &'static str, handlers: &'static [&'static str]) -> Category {
    Category {
        id,
        handlers,
        own: &[],
        extra: Extra::None,
        preselected: true,
        cost: None,
        irreversible: false,
    }
}

const fn costly(
    id: &'static str,
    handlers: &'static [&'static str],
    cost: CleanupCost,
    irreversible: bool,
) -> Category {
    Category {
        id,
        handlers,
        own: &[],
        extra: Extra::None,
        preselected: false,
        cost: Some(cost),
        irreversible,
    }
}

/// The GPU drivers' own shader caches: NVIDIA KB 5735 (DXCache, GLCache,
/// NV_Cache) and Epic's Fortnite DX12 article (PerDriverVersion, AMD DxCache).
const SHADER_ROOTS: &[OwnRoot] = &[
    OwnRoot {
        base: Base::LocalAppData,
        path: r"NVIDIA\DXCache",
    },
    OwnRoot {
        base: Base::LocalAppData,
        path: r"NVIDIA\GLCache",
    },
    OwnRoot {
        base: Base::LocalAppData,
        path: r"NVIDIA\PerDriverVersion\DXCache",
    },
    OwnRoot {
        base: Base::ProgramData,
        path: r"NVIDIA Corporation\NV_Cache",
    },
    OwnRoot {
        base: Base::LocalAppData,
        path: r"AMD\DxCache",
    },
];

pub(crate) const CATEGORIES: &[Category] = &[
    safe("temp.user", &["Temporary Files"]),
    safe(
        "temp.setup",
        &["Temporary Setup Files", "Active Setup Temp Folders"],
    ),
    safe("cache.internet", &["Internet Cache Files"]),
    safe("cache.thumbnails", &["Thumbnail Cache"]),
    safe(
        "cache.delivery-optimization",
        &["Delivery Optimization Files"],
    ),
    safe("logs.error-reports", &["Windows Error Reporting Files"]),
    safe(
        "logs.memory-dumps",
        &[
            "System error memory dump files",
            "System error minidump files",
        ],
    ),
    safe(
        "logs.setup",
        &[
            "Setup Log Files",
            "Windows Upgrade Log Files",
            "Windows Reset Log Files",
            "Old ChkDsk Files",
        ],
    ),
    safe(
        "logs.feedback",
        &[
            "Feedback Hub Archive log files",
            "Diagnostic Data Viewer database files",
        ],
    ),
    safe("update.cleanup", &["Update Cleanup"]),
    safe(
        "update.discarded",
        &[
            "Upgrade Discarded Files",
            "RetailDemo Offline Content",
            "Downloaded Program Files",
        ],
    ),
    safe("defender.cleanup", &["Windows Defender"]),
    costly(
        "recycle-bin",
        &["Recycle Bin"],
        CleanupCost::DeletesYourFiles,
        true,
    ),
    Category {
        own: SHADER_ROOTS,
        ..costly(
            "cache.shaders",
            &["D3D Shader Cache"],
            CleanupCost::ShaderRebuild,
            false,
        )
    },
    costly(
        "windows.previous",
        &["Previous Installations"],
        CleanupCost::NoWindowsRollback,
        true,
    ),
    costly(
        "windows.esd",
        &["Windows ESD installation files"],
        CleanupCost::ResetDownloads,
        false,
    ),
    costly(
        "drivers.old",
        &["Device Driver Packages"],
        CleanupCost::NoDriverRollback,
        true,
    ),
    costly(
        "language.unused",
        &["Language Pack"],
        CleanupCost::LanguageDownload,
        false,
    ),
    Category {
        extra: Extra::ResetBase,
        ..costly(
            "update.reset-base",
            &[],
            CleanupCost::UpdatesPermanent,
            true,
        )
    },
];

pub(crate) fn find(id: &str) -> Option<&'static Category> {
    CATEGORIES.iter().find(|c| c.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_categories_keep_their_rules() {
        let mut ids: Vec<&str> = CATEGORIES.iter().map(|c| c.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), CATEGORIES.len(), "ids are unique");
        let mut handlers: Vec<&str> = CATEGORIES
            .iter()
            .flat_map(|c| c.handlers)
            .copied()
            .collect();
        let all = handlers.len();
        handlers.sort_unstable();
        handlers.dedup();
        assert_eq!(handlers.len(), all, "a handler belongs to one category");
        for c in CATEGORIES {
            assert!(
                !c.handlers.is_empty() || !c.own.is_empty() || c.extra != Extra::None,
                "{} cleans something",
                c.id
            );
            assert_eq!(
                c.preselected,
                c.cost.is_none(),
                "{}: only what costs nothing is preselected",
                c.id
            );
            assert!(!(c.irreversible && c.preselected), "{}", c.id);
            for root in c.own {
                assert!(!root.path.contains(".."), "{}", root.path);
                assert!(!root.path.starts_with('\\'), "{}", root.path);
                assert!(
                    root.path.split('\\').count() >= 2,
                    "{} is not a shared folder",
                    root.path
                );
            }
        }
    }

    #[test]
    fn the_users_own_folders_are_never_offered() {
        let handlers: Vec<&str> = CATEGORIES
            .iter()
            .flat_map(|c| c.handlers)
            .copied()
            .collect();
        for kept in ["DownloadsFolder", "User file versions"] {
            assert!(!handlers.contains(&kept), "{kept}");
        }
    }
}
