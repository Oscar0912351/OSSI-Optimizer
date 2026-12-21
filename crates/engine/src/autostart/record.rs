//! What Windows recorded in the first 90 seconds after each sign-in
//! (15 §4): `%WINDIR%\System32\wdi\LogFiles\StartupInfo\<SID>_StartupInfo<N>.xml`,
//! written by the Diagnostic Policy Service, at most five per user, readable
//! only with elevation. Task Manager's "Startup impact" is built from the
//! same files.

use std::path::{Path, PathBuf};

use quick_xml::events::Event;
use quick_xml::{Reader, XmlVersion};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::ops::startup::program;
use crate::profile::{failed, ProbeResult, UnknownReason};
use crate::sys::shell;

/// Microsoft's thresholds for Task Manager's impact ("Startup apps",
/// learn.microsoft.com): CPU in milliseconds, disk in bytes.
const HIGH_CPU_MS: u64 = 1000;
const HIGH_DISK: u64 = 3 * 1024 * 1024;
const MEDIUM_CPU_MS: u64 = 300;
const MEDIUM_DISK: u64 = 300 * 1024;

/// Task Manager's three levels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum Impact {
    Low,
    Medium,
    High,
}

pub(crate) fn level(cpu_ms: u64, disk_bytes: u64) -> Impact {
    if cpu_ms > HIGH_CPU_MS || disk_bytes > HIGH_DISK {
        Impact::High
    } else if cpu_ms >= MEDIUM_CPU_MS || disk_bytes >= MEDIUM_DISK {
        Impact::Medium
    } else {
        Impact::Low
    }
}

/// One process in a recording. `key` and `parent` are PID plus start time,
/// so a PID Windows reused is never taken for the parent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Recorded {
    pub(crate) image: String,
    pub(crate) key: (u32, String),
    pub(crate) parent: (u32, String),
    pub(crate) cpu_us: u64,
    pub(crate) disk_bytes: u64,
}

/// One sign-in Windows recorded.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SignIn {
    pub(crate) at: OffsetDateTime,
    pub(crate) processes: Vec<Recorded>,
}

/// A path as compared: lower case, backslashes, no `\\?\` prefix.
pub(crate) fn normal(path: &str) -> String {
    let path = path.trim().replace('/', "\\").to_lowercase();
    path.strip_prefix(r"\\?\")
        .map(str::to_owned)
        .unwrap_or(path)
}

#[derive(Default)]
struct Partial {
    name: Option<String>,
    pid: Option<u32>,
    start: String,
    command: String,
    parent_pid: Option<u32>,
    parent_start: String,
    cpu_us: Option<u64>,
    disk_bytes: Option<u64>,
}

impl Partial {
    fn finish(self) -> Option<Recorded> {
        // Old builds truncate `Name`; the command line then names the program.
        let image = self
            .name
            .filter(|name| name.contains(":\\") && name.to_lowercase().ends_with(".exe"))
            .or_else(|| program(&self.command))?;
        Some(Recorded {
            image: normal(&image),
            key: (self.pid?, self.start),
            parent: (self.parent_pid.unwrap_or(0), self.parent_start),
            cpu_us: self.cpu_us.unwrap_or(0),
            disk_bytes: self.disk_bytes.unwrap_or(0),
        })
    }
}

/// The processes in one StartupInfo file. Entries without a PID or program
/// are left out.
pub(crate) fn parse(xml: &str) -> Result<Vec<Recorded>, String> {
    let mut reader = Reader::from_str(xml);
    let mut processes = Vec::new();
    let mut current: Option<Partial> = None;
    let mut field: Option<&'static str> = None;
    let mut text = String::new();
    loop {
        match reader.read_event().map_err(|e| e.to_string())? {
            Event::Start(start) => {
                // Compare the tag bytes in place; a StartupInfo file has one
                // element per field and needs no String per tag.
                if start.local_name().as_ref() == "Process" {
                    let mut partial = Partial::default();
                    for attribute in start.attributes() {
                        let attribute = attribute.map_err(|e| e.to_string())?;
                        let value = attribute
                            .normalized_value(XmlVersion::Implicit1_0)
                            .map_err(|e| e.to_string())?;
                        match attribute.key.local_name().as_ref() {
                            "Name" => partial.name = Some(value.into_owned()),
                            "PID" => partial.pid = value.trim().parse().ok(),
                            _ => {}
                        }
                    }
                    current = Some(partial);
                } else if current.is_some() {
                    field = match start.local_name().as_ref() {
                        "StartTime" => Some("StartTime"),
                        "CommandLine" => Some("CommandLine"),
                        "ParentPID" => Some("ParentPID"),
                        "ParentStartTime" => Some("ParentStartTime"),
                        "CpuUsage" => Some("CpuUsage"),
                        "DiskUsage" => Some("DiskUsage"),
                        _ => None,
                    };
                    text.clear();
                }
            }
            Event::Text(t) => text.push_str(&t.xml10_content()),
            Event::CData(t) => text.push_str(&t.into_inner()),
            Event::GeneralRef(r) => {
                let raw = format!("&{};", r.into_inner());
                text.push_str(&quick_xml::escape::unescape(&raw).unwrap_or_default());
            }
            Event::End(end) => {
                if end.local_name().as_ref() == "Process" {
                    processes.extend(current.take().and_then(Partial::finish));
                } else if let (Some(partial), Some(name)) = (current.as_mut(), field.take()) {
                    let value = text.trim();
                    match name {
                        "StartTime" => partial.start = value.to_owned(),
                        "CommandLine" => partial.command = value.to_owned(),
                        "ParentPID" => partial.parent_pid = value.parse().ok(),
                        "ParentStartTime" => partial.parent_start = value.to_owned(),
                        "CpuUsage" => partial.cpu_us = value.parse().ok(),
                        "DiskUsage" => partial.disk_bytes = value.parse().ok(),
                        _ => {}
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    Ok(processes)
}

/// The text of a file Windows writes as UTF-16 with a byte order mark.
pub(crate) fn decode(bytes: &[u8]) -> String {
    match bytes {
        [0xFF, 0xFE, rest @ ..] => String::from_utf16_lossy(&crate::sys::utf16_units(rest)),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

fn folder() -> PathBuf {
    Path::new(&shell::expand("%SystemRoot%")).join(r"System32\wdi\LogFiles\StartupInfo")
}

/// The sign-ins Windows recorded for `sid`, newest first. A file that
/// cannot be parsed is logged and left out.
pub(crate) fn read(sid: &str) -> ProbeResult<Vec<SignIn>> {
    let dir = folder();
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            return Err(UnknownReason::NeedsElevation)
        }
        Err(error) => return Err(failed(&format!("{}: {error}", dir.display()))),
    };
    let prefix = format!("{}_startupinfo", sid.to_lowercase());
    let mut sign_ins = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_lowercase();
        if !name.starts_with(&prefix) || !name.ends_with(".xml") {
            continue;
        }
        let path = entry.path();
        let at = match entry.metadata().and_then(|m| m.modified()) {
            Ok(modified) => OffsetDateTime::from(modified),
            Err(error) => {
                log::warn!("autostart: {} has no time: {error}", path.display());
                continue;
            }
        };
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) => {
                log::warn!("autostart: {} could not be read: {error}", path.display());
                continue;
            }
        };
        match parse(&decode(&bytes)) {
            Ok(processes) => sign_ins.push(SignIn { at, processes }),
            Err(error) => log::warn!("autostart: {} could not be parsed: {error}", path.display()),
        }
    }
    sign_ins.sort_by_key(|s| std::cmp::Reverse(s.at));
    Ok(sign_ins)
}

/// What a startup app is recognised by among processes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Matcher {
    /// The program itself, normalised.
    pub(crate) program: Option<String>,
    /// A folder that holds only this product, normalised with a trailing
    /// backslash: a packaged app's folder, or the folder of the program when
    /// it is the product's own (see [`own_folder`]).
    pub(crate) folder: Option<String>,
}

impl Matcher {
    pub(crate) fn matches(&self, image: &str) -> bool {
        self.program.as_deref() == Some(image)
            || self.folder.as_deref().is_some_and(|f| image.starts_with(f))
    }
}

/// Folders that hold many products, so never stand for one.
const SHARED: [&str; 16] = [
    "program files",
    "program files (x86)",
    "common files",
    "programdata",
    "appdata",
    "local",
    "roaming",
    "locallow",
    "programs",
    "users",
    "desktop",
    "downloads",
    "documents",
    "temp",
    "bin",
    "windowsapps",
];

/// The folder of `program` when it belongs to one product: at least three
/// levels deep, not a shared folder and not in the Windows folder. Updaters
/// such as `Discord\Update.exe` start the app from a sibling folder and exit,
/// so the running app is only found by its folder.
pub(crate) fn own_folder(program: &str, windows_dir: &str) -> Option<String> {
    let program = normal(program);
    let (folder, _) = program.rsplit_once('\\')?;
    let last = folder.rsplit('\\').next()?;
    let depth = folder.matches('\\').count();
    let folder = format!("{folder}\\");
    (depth >= 2 && !SHARED.contains(&last) && !folder.starts_with(windows_dir)).then_some(folder)
}

/// A process tree: image and the index of the parent, when it is known.
pub(crate) struct Node<'a> {
    pub(crate) image: &'a str,
    pub(crate) parent: Option<usize>,
}

/// The processes that belong to each matcher: those it matches whose parent
/// it does not match, and everything they started, up to where another
/// app's own process begins. Each process belongs to one matcher at most,
/// the first.
pub(crate) fn attribute(nodes: &[Node], matchers: &[Matcher]) -> Vec<Vec<usize>> {
    let mut children = vec![Vec::new(); nodes.len()];
    for (i, node) in nodes.iter().enumerate() {
        if let Some(parent) = node.parent.filter(|&p| p != i) {
            children[parent].push(i);
        }
    }
    let mut root_of: Vec<Option<usize>> = vec![None; nodes.len()];
    for (m, matcher) in matchers.iter().enumerate() {
        for (i, node) in nodes.iter().enumerate() {
            let own = matcher.matches(node.image);
            let parent_own = node.parent.is_some_and(|p| matcher.matches(nodes[p].image));
            if root_of[i].is_none() && own && !parent_own {
                root_of[i] = Some(m);
            }
        }
    }
    let mut taken = vec![false; nodes.len()];
    (0..matchers.len())
        .map(|m| {
            let mut queue: Vec<usize> = (0..nodes.len())
                .filter(|&i| root_of[i] == Some(m))
                .collect();
            let mut owned = Vec::new();
            while let Some(i) = queue.pop() {
                if taken[i] {
                    continue;
                }
                taken[i] = true;
                owned.push(i);
                queue.extend(
                    children[i]
                        .iter()
                        .copied()
                        .filter(|&c| !taken[c] && root_of[c].is_none_or(|r| r == m)),
                );
            }
            owned.sort_unstable();
            owned
        })
        .collect()
}

/// One app's share of a sign-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Usage {
    pub(crate) cpu_us: u64,
    pub(crate) disk_bytes: u64,
}

/// Each matcher's usage in one sign-in, `None` when none of its processes
/// ran.
pub(crate) fn usage(sign_in: &SignIn, matchers: &[Matcher]) -> Vec<Option<Usage>> {
    let index: std::collections::HashMap<&(u32, String), usize> = sign_in
        .processes
        .iter()
        .enumerate()
        .map(|(i, p)| (&p.key, i))
        .collect();
    let nodes: Vec<Node> = sign_in
        .processes
        .iter()
        .map(|p| Node {
            image: &p.image,
            parent: index.get(&p.parent).copied(),
        })
        .collect();
    attribute(&nodes, matchers)
        .into_iter()
        .map(|owned| {
            (!owned.is_empty()).then(|| {
                owned.iter().fold(Usage::default(), |sum, &i| Usage {
                    cpu_us: sum.cpu_us + sign_in.processes[i].cpu_us,
                    disk_bytes: sum.disk_bytes + sign_in.processes[i].disk_bytes,
                })
            })
        })
        .collect()
}

/// An app's impact at sign-in: the average over the recorded sign-ins it
/// ran in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct SignInImpact {
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub cpu_ms: u64,
    #[cfg_attr(feature = "specta", specta(type = specta_typescript::Number))]
    pub disk_bytes: u64,
    pub level: Impact,
    /// How many of the recorded sign-ins it ran in.
    pub sign_ins: u32,
}

pub(crate) fn impacts(sign_ins: &[SignIn], matchers: &[Matcher]) -> Vec<Option<SignInImpact>> {
    let per_sign_in: Vec<Vec<Option<Usage>>> =
        sign_ins.iter().map(|s| usage(s, matchers)).collect();
    (0..matchers.len())
        .map(|m| {
            let found: Vec<Usage> = per_sign_in.iter().filter_map(|u| u[m]).collect();
            let n = found.len() as u64;
            (n > 0).then(|| {
                let cpu_ms = found.iter().map(|u| u.cpu_us).sum::<u64>() / n / 1000;
                let disk_bytes = found.iter().map(|u| u.disk_bytes).sum::<u64>() / n;
                SignInImpact {
                    cpu_ms,
                    disk_bytes,
                    level: level(cpu_ms, disk_bytes),
                    sign_ins: n as u32,
                }
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"<?xml version="1.0" encoding="UTF-16"?>
<StartupData IntervalStartMs="9755" IntervalEndMs="99755">
	<Process Name="C:\Windows\explorer.exe" PID="6488" StartedInTraceSec="9.931">
		<StartTime>2026/09/22:19:57:54.9845834</StartTime>
		<CommandLine><![CDATA[C:\WINDOWS\Explorer.EXE]]></CommandLine>
		<DiskUsage Units="bytes">159735296</DiskUsage>
		<CpuUsage Units="us">10160199</CpuUsage>
		<ParentPID>6228</ParentPID>
		<ParentStartTime>2026/09/22:19:57:54.9662086</ParentStartTime>
		<ParentName>userinit.exe</ParentName>
	</Process>
	<Process Name="C:\Users\u\AppData\Local\Discord\Update.exe" PID="900" StartedInTraceSec="12.0">
		<StartTime>2026/09/22:19:58:00.1</StartTime>
		<CommandLine>"C:\Users\u\AppData\Local\Discord\Update.exe" --processStart &quot;Discord.exe&quot;</CommandLine>
		<DiskUsage Units="bytes">1000</DiskUsage>
		<CpuUsage Units="us">200000</CpuUsage>
		<ParentPID>6488</ParentPID>
		<ParentStartTime>2026/09/22:19:57:54.9845834</ParentStartTime>
	</Process>
	<Process Name="C:\Users\u\AppData\Local\Discord\app-1.0\Discord.exe" PID="901" StartedInTraceSec="13.0">
		<StartTime>2026/09/22:19:58:01.2</StartTime>
		<DiskUsage Units="bytes">4000000</DiskUsage>
		<CpuUsage Units="us">900000</CpuUsage>
		<ParentPID>900</ParentPID>
		<ParentStartTime>2026/09/22:19:58:00.1</ParentStartTime>
	</Process>
	<Process Name="C:\Tools\helper.exe" PID="902" StartedInTraceSec="14.0">
		<StartTime>2026/09/22:19:58:02.0</StartTime>
		<DiskUsage Units="bytes">5</DiskUsage>
		<CpuUsage Units="us">5000</CpuUsage>
		<ParentPID>900</ParentPID>
		<ParentStartTime>2026/09/22:19:00:00.0</ParentStartTime>
	</Process>
	<Process Name="C:\Devi" PID="903" StartedInTraceSec="15.0">
		<StartTime>2026/09/22:19:58:03.0</StartTime>
		<CommandLine><![CDATA["C:\Program Files\Slack\slack.exe" --startup]]></CommandLine>
		<DiskUsage Units="bytes">10</DiskUsage>
		<CpuUsage Units="us">10</CpuUsage>
		<ParentPID>6488</ParentPID>
		<ParentStartTime>2026/09/22:19:57:54.9845834</ParentStartTime>
	</Process>
</StartupData>"#;

    fn sign_in() -> SignIn {
        SignIn {
            at: OffsetDateTime::UNIX_EPOCH,
            processes: parse(SAMPLE).expect("parses"),
        }
    }

    fn program_matcher(path: &str) -> Matcher {
        Matcher {
            program: Some(normal(path)),
            folder: None,
        }
    }

    #[test]
    fn a_startup_info_file_is_parsed() {
        let processes = parse(SAMPLE).expect("parses");
        assert_eq!(processes.len(), 5);
        assert_eq!(processes[0].image, r"c:\windows\explorer.exe");
        assert_eq!(processes[0].cpu_us, 10_160_199);
        assert_eq!(processes[0].disk_bytes, 159_735_296);
        assert_eq!(
            processes[1].parent,
            (6488, "2026/09/22:19:57:54.9845834".into())
        );
        // A truncated name falls back to the command line.
        assert_eq!(processes[4].image, r"c:\program files\slack\slack.exe");
    }

    #[test]
    fn utf16_with_a_byte_order_mark_is_decoded() {
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend("<a/>".encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(decode(&bytes), "<a/>");
    }

    #[test]
    fn children_count_but_a_reused_pid_does_not() {
        let usage = usage(
            &sign_in(),
            &[program_matcher(
                r"C:\Users\u\AppData\Local\Discord\Update.exe",
            )],
        );
        // Update.exe and Discord.exe; helper.exe names PID 900 with another
        // start time, so it is not a child.
        assert_eq!(
            usage[0],
            Some(Usage {
                cpu_us: 1_100_000,
                disk_bytes: 4_001_000
            })
        );
    }

    #[test]
    fn another_apps_own_process_is_its_own() {
        let usage = usage(
            &sign_in(),
            &[
                program_matcher(r"C:\Users\u\AppData\Local\Discord\Update.exe"),
                program_matcher(r"C:\Users\u\AppData\Local\Discord\app-1.0\Discord.exe"),
                program_matcher(r"C:\Missing\app.exe"),
            ],
        );
        // Update.exe started Discord.exe, but Discord.exe is listed itself.
        assert_eq!(usage[0].map(|u| u.cpu_us), Some(200_000));
        assert_eq!(usage[1].map(|u| u.cpu_us), Some(900_000));
        assert_eq!(usage[2], None);
        // Two entries for the same program: the first has it.
        let twice = super::usage(
            &sign_in(),
            &[
                program_matcher(r"C:\Program Files\Slack\slack.exe"),
                program_matcher(r"C:\Program Files\Slack\slack.exe"),
            ],
        );
        assert!(twice[0].is_some());
        assert_eq!(twice[1], None);
    }

    #[test]
    fn only_a_products_own_folder_stands_for_it() {
        let windows = r"c:\windows\";
        assert_eq!(
            own_folder(r"C:\Users\u\AppData\Local\Discord\Update.exe", windows).as_deref(),
            Some(r"c:\users\u\appdata\local\discord\")
        );
        assert_eq!(
            own_folder(r"C:\Users\u\AppData\Local\app.exe", windows),
            None
        );
        assert_eq!(own_folder(r"C:\Program Files\app.exe", windows), None);
        assert_eq!(own_folder(r"C:\Tools\app.exe", windows), None);
        assert_eq!(
            own_folder(r"C:\Windows\System32\SecurityHealthSystray.exe", windows),
            None
        );
        assert_eq!(
            own_folder(
                r"C:\Program Files\SteelSeries\GG\SteelSeriesGGEZ.exe",
                windows
            )
            .as_deref(),
            Some(r"c:\program files\steelseries\gg\")
        );
    }

    #[test]
    fn microsofts_thresholds_decide_the_level() {
        assert_eq!(level(1001, 0), Impact::High);
        assert_eq!(level(0, 3 * 1024 * 1024 + 1), Impact::High);
        assert_eq!(level(1000, 3 * 1024 * 1024), Impact::Medium);
        assert_eq!(level(300, 0), Impact::Medium);
        assert_eq!(level(0, 300 * 1024), Impact::Medium);
        assert_eq!(level(299, 300 * 1024 - 1), Impact::Low);
    }

    #[test]
    fn the_impact_is_the_average_of_the_sign_ins_an_app_ran_in() {
        let mut later = sign_in();
        later
            .processes
            .retain(|p| p.image.ends_with("explorer.exe"));
        let matchers = [
            program_matcher(r"C:\Windows\explorer.exe"),
            program_matcher(r"C:\Users\u\AppData\Local\Discord\Update.exe"),
            program_matcher(r"C:\Missing\app.exe"),
        ];
        let impacts = impacts(&[later, sign_in()], &matchers);
        let discord = impacts[1].as_ref().expect("ran once");
        assert_eq!(discord.sign_ins, 1);
        assert_eq!(discord.cpu_ms, 1100);
        assert_eq!(discord.level, Impact::High);
        assert_eq!(impacts[0].as_ref().map(|i| i.sign_ins), Some(2));
        // Explorer started Discord's updater, but Discord is its own app.
        assert_eq!(impacts[0].as_ref().map(|i| i.cpu_ms), Some(10_160));
        assert_eq!(impacts[2], None);
    }
}
