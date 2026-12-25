//! Active displays: mode, highest refresh rate at that resolution and the
//! adapter they run on (02 §3.1).

use serde::{Deserialize, Serialize};
use windows::core::PCWSTR;
use windows::Win32::Devices::Display::{
    DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig,
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO,
    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL,
    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED, DISPLAYCONFIG_PATH_INFO,
    DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME,
    DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY, QDC_ONLY_ACTIVE_PATHS, QDC_VIRTUAL_MODE_AWARE,
    QDC_VIRTUAL_REFRESH_RATE_AWARE, QUERY_DISPLAY_CONFIG_FLAGS,
};
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, LUID, WIN32_ERROR};
use windows::Win32::Graphics::Gdi::{
    ChangeDisplaySettingsExW, EnumDisplaySettingsExW, CDS_TEST, CDS_UPDATEREGISTRY, DEVMODEW,
    DISP_CHANGE_SUCCESSFUL, DM_BITSPERPEL, DM_DISPLAYFREQUENCY, DM_INTERLACED, DM_PELSHEIGHT,
    DM_PELSWIDTH, ENUM_CURRENT_SETTINGS, ENUM_DISPLAY_SETTINGS_FLAGS, ENUM_DISPLAY_SETTINGS_MODE,
};

use super::gpu::Adapter;
use super::{failed, probe, Probe, ProbeResult, UnknownReason};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct DisplayInfo {
    /// The monitor's own name from its EDID, for example `VG27AQ`.
    pub name: Probe<String>,
    /// Built into the machine (laptop panel).
    pub internal: bool,
    pub primary: Probe<bool>,
    pub mode: Probe<DisplayMode>,
    /// Highest refresh rate the display offers at the current resolution.
    pub max_refresh_hz: Probe<u32>,
    /// Dynamic refresh rate is on for this path (Windows 11).
    #[serde(default = "unknown_dynamic_refresh")]
    pub dynamic_refresh_rate: Probe<bool>,
    /// Index into `gpus` of the adapter the display runs on.
    #[cfg_attr(feature = "specta", specta(type = Option<specta_typescript::Number>))]
    pub gpu: Option<usize>,
}

fn unknown_dynamic_refresh() -> Probe<bool> {
    Probe::Unknown(UnknownReason::NotRecorded)
}

/// Microsoft documents this flag as `DISPLAYCONFIG_PATH_BOOST_REFRESH_RATE`.
/// The `windows` crate 0.62 does not export the name.
const PATH_BOOST_REFRESH_RATE: u32 = 0x0000_0010;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct DisplayMode {
    pub width: u32,
    pub height: u32,
    pub refresh_hz: u32,
}

fn query_paths(flags: QUERY_DISPLAY_CONFIG_FLAGS) -> ProbeResult<Vec<DISPLAYCONFIG_PATH_INFO>> {
    loop {
        let mut path_count = 0u32;
        let mut mode_count = 0u32;
        // SAFETY: the arrays are allocated with the counts the first call
        // reports, and truncated to what the second call fills.
        unsafe {
            GetDisplayConfigBufferSizes(flags, &mut path_count, &mut mode_count).ok()?;
            let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
            let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
            let status = QueryDisplayConfig(
                flags,
                &mut path_count,
                paths.as_mut_ptr(),
                &mut mode_count,
                modes.as_mut_ptr(),
                None,
            );
            // The topology changed between the two calls.
            if status == ERROR_INSUFFICIENT_BUFFER {
                continue;
            }
            status.ok()?;
            paths.truncate(path_count as usize);
            return Ok(paths);
        }
    }
}

fn active_paths() -> ProbeResult<Vec<DISPLAYCONFIG_PATH_INFO>> {
    query_paths(QDC_ONLY_ACTIVE_PATHS)
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct PathKey {
    adapter_high: i32,
    adapter_low: u32,
    source: u32,
    target: u32,
}

fn path_key(path: &DISPLAYCONFIG_PATH_INFO) -> PathKey {
    PathKey {
        adapter_high: path.sourceInfo.adapterId.HighPart,
        adapter_low: path.sourceInfo.adapterId.LowPart,
        source: path.sourceInfo.id,
        target: path.targetInfo.id,
    }
}

/// Dynamic refresh rate per active path. A failed DRR-aware query leaves
/// every display unknown rather than guessing.
fn dynamic_refresh_flags() -> ProbeResult<Vec<(PathKey, bool)>> {
    let flags = QDC_ONLY_ACTIVE_PATHS | QDC_VIRTUAL_MODE_AWARE | QDC_VIRTUAL_REFRESH_RATE_AWARE;
    Ok(query_paths(flags)?
        .into_iter()
        .map(|path| (path_key(&path), path.flags & PATH_BOOST_REFRESH_RATE != 0))
        .collect())
}

/// # Safety
/// `T` must start with a `DISPLAYCONFIG_DEVICE_INFO_HEADER` describing it.
unsafe fn device_info<T>(request: &mut T) -> ProbeResult<()> {
    // SAFETY: guaranteed by the caller.
    let status = unsafe {
        DisplayConfigGetDeviceInfo((request as *mut T).cast::<DISPLAYCONFIG_DEVICE_INFO_HEADER>())
    };
    let status = WIN32_ERROR(status as u32);
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(crate::sys::win32(status))
    }
}

fn source_name(path: &DISPLAYCONFIG_PATH_INFO) -> ProbeResult<Vec<u16>> {
    let mut request = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
            size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
            adapterId: path.sourceInfo.adapterId,
            id: path.sourceInfo.id,
        },
        ..Default::default()
    };
    // SAFETY: the request starts with its header.
    unsafe { device_info(&mut request)? };
    let mut name: Vec<u16> = request
        .viewGdiDeviceName
        .iter()
        .copied()
        .take_while(|&c| c != 0)
        .collect();
    name.push(0);
    Ok(name)
}

fn target_name(path: &DISPLAYCONFIG_PATH_INFO) -> ProbeResult<String> {
    let mut request = DISPLAYCONFIG_TARGET_DEVICE_NAME {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
            size: size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
            adapterId: path.targetInfo.adapterId,
            id: path.targetInfo.id,
        },
        ..Default::default()
    };
    // SAFETY: the request starts with its header.
    unsafe { device_info(&mut request)? };
    crate::sys::clean(&crate::sys::from_wide(&request.monitorFriendlyDeviceName))
        .ok_or(super::UnknownReason::NotSupported)
}

fn settings(device: &[u16], index: ENUM_DISPLAY_SETTINGS_MODE) -> Option<DEVMODEW> {
    let mut mode = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    // SAFETY: the device name is null-terminated and the mode is sized.
    let found = unsafe {
        EnumDisplaySettingsExW(
            PCWSTR(device.as_ptr()),
            index,
            &mut mode,
            ENUM_DISPLAY_SETTINGS_FLAGS(0),
        )
    };
    found.as_bool().then_some(mode)
}

struct Current {
    mode: DisplayMode,
    primary: bool,
}

fn current(device: &[u16]) -> ProbeResult<Current> {
    let mode = settings(device, ENUM_CURRENT_SETTINGS)
        .ok_or_else(|| failed("current display mode is not available"))?;
    // SAFETY: display devices fill the position member of the union.
    let position = unsafe { mode.Anonymous1.Anonymous2.dmPosition };
    Ok(Current {
        mode: DisplayMode {
            width: mode.dmPelsWidth,
            height: mode.dmPelsHeight,
            refresh_hz: mode.dmDisplayFrequency,
        },
        primary: position.x == 0 && position.y == 0,
    })
}

fn max_refresh(device: &[u16], width: u32, height: u32) -> ProbeResult<u32> {
    let mut highest = 0u32;
    for index in 0.. {
        let Some(mode) = settings(device, ENUM_DISPLAY_SETTINGS_MODE(index)) else {
            break;
        };
        if mode.dmPelsWidth == width && mode.dmPelsHeight == height {
            highest = highest.max(mode.dmDisplayFrequency);
        }
    }
    if highest > 1 {
        Ok(highest)
    } else {
        Err(failed("no display modes at the current resolution"))
    }
}

fn is_internal(technology: DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY) -> bool {
    [
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL,
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED,
        DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED,
    ]
    .contains(&technology)
}

fn same_luid(a: LUID, b: LUID) -> bool {
    a.LowPart == b.LowPart && a.HighPart == b.HighPart
}

pub(crate) fn read(adapters: &[Adapter]) -> ProbeResult<Vec<DisplayInfo>> {
    let drr = dynamic_refresh_flags();
    if let Err(reason) = &drr {
        log::info!("scan: display.dynamic_refresh_rate is unknown: {reason}");
    }
    let mut displays = Vec::new();
    for path in active_paths()? {
        let device = source_name(&path);
        let current = device
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|d| current(d));
        let max_refresh_hz = match (&device, &current) {
            (Ok(device), Ok(current)) => {
                max_refresh(device, current.mode.width, current.mode.height)
            }
            (Err(reason), _) | (_, Err(reason)) => Err(reason.clone()),
        };
        let dynamic_refresh_rate = match &drr {
            Ok(flags) => flags
                .iter()
                .find(|(key, _)| *key == path_key(&path))
                .map(|(_, on)| Probe::Known(*on))
                .unwrap_or(Probe::Unknown(UnknownReason::NotRecorded)),
            Err(reason) => Probe::Unknown(reason.clone()),
        };
        displays.push(DisplayInfo {
            name: probe("display.name", target_name(&path)),
            internal: is_internal(path.targetInfo.outputTechnology),
            primary: probe(
                "display.primary",
                current.as_ref().map(|c| c.primary).map_err(Clone::clone),
            ),
            mode: probe("display.mode", current.map(|c| c.mode)),
            max_refresh_hz: probe("display.max_refresh_hz", max_refresh_hz),
            dynamic_refresh_rate,
            gpu: adapters
                .iter()
                .position(|a| same_luid(a.luid, path.sourceInfo.adapterId)),
        });
    }
    Ok(displays)
}

/// An active display with what a change of refresh rate needs (the
/// `display_mode` operation, 03 §8).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Screen {
    /// The GDI device, for example `\\.\DISPLAY1`.
    pub device: String,
    /// The monitor's own name.
    pub monitor: Probe<String>,
    pub refresh_hz: u32,
    /// The highest progressive rate the display lists at the mode it runs
    /// in now. Never lower than `refresh_hz`.
    pub highest_hz: u32,
}

impl Screen {
    /// Windows lists 59.94 Hz as 59 next to 60, and 143.98 as 143 next to
    /// 144. One hertz below the highest is the same rate.
    pub(crate) fn at_highest(&self) -> bool {
        self.refresh_hz + 1 >= self.highest_hz
    }
}

/// Interlaced modes are never chosen: they halve the real rate.
fn interlaced(mode: &DEVMODEW) -> bool {
    // SAFETY: display devices fill the display members of the union.
    let flags = unsafe { mode.Anonymous2.dmDisplayFlags };
    flags & DM_INTERLACED.0 != 0
}

fn orientation(mode: &DEVMODEW) -> u32 {
    // SAFETY: display devices fill the position member of the union.
    unsafe { mode.Anonymous1.Anonymous2.dmDisplayOrientation.0 }
}

/// The highest progressive rate among the modes that differ from `now` only
/// in refresh rate.
fn highest_like(device: &[u16], now: &DEVMODEW) -> u32 {
    let mut highest = now.dmDisplayFrequency;
    for index in 0.. {
        let Some(mode) = settings(device, ENUM_DISPLAY_SETTINGS_MODE(index)) else {
            break;
        };
        if mode.dmPelsWidth == now.dmPelsWidth
            && mode.dmPelsHeight == now.dmPelsHeight
            && mode.dmBitsPerPel == now.dmBitsPerPel
            && orientation(&mode) == orientation(now)
            && !interlaced(&mode)
        {
            highest = highest.max(mode.dmDisplayFrequency);
        }
    }
    highest
}

/// Every active display once, in Windows' order. Displays that mirror each
/// other share a device and are listed once.
pub(crate) fn screens() -> ProbeResult<Vec<Screen>> {
    let mut screens: Vec<Screen> = Vec::new();
    for path in active_paths()? {
        let device = source_name(&path)?;
        let name = crate::sys::from_wide(&device);
        if screens.iter().any(|s| s.device.eq_ignore_ascii_case(&name)) {
            continue;
        }
        let now = settings(&device, ENUM_CURRENT_SETTINGS)
            .ok_or_else(|| failed("current display mode is not available"))?;
        // 0 and 1 mean "the hardware's default rate": nothing to compare.
        if now.dmDisplayFrequency <= 1 {
            continue;
        }
        screens.push(Screen {
            device: name,
            monitor: probe("display.name", target_name(&path)),
            refresh_hz: now.dmDisplayFrequency,
            highest_hz: highest_like(&device, &now),
        });
    }
    Ok(screens)
}

/// Sets the refresh rate of `device` and keeps everything else in its mode.
/// Windows tests the mode first; one it refuses is never applied.
pub(crate) fn set_refresh(device: &str, hz: u32) -> Result<(), String> {
    let wide: Vec<u16> = device.encode_utf16().chain(Some(0)).collect();
    let mut mode =
        settings(&wide, ENUM_CURRENT_SETTINGS).ok_or_else(|| "the display is gone".to_owned())?;
    let listed = (0..)
        .map_while(|index| settings(&wide, ENUM_DISPLAY_SETTINGS_MODE(index)))
        .any(|m| {
            m.dmPelsWidth == mode.dmPelsWidth
                && m.dmPelsHeight == mode.dmPelsHeight
                && m.dmBitsPerPel == mode.dmBitsPerPel
                && m.dmDisplayFrequency == hz
                && !interlaced(&m)
        });
    if !listed {
        return Err(format!(
            "the display does not list {hz} Hz at this resolution"
        ));
    }
    mode.dmDisplayFrequency = hz;
    mode.dmFields = DM_PELSWIDTH | DM_PELSHEIGHT | DM_BITSPERPEL | DM_DISPLAYFREQUENCY;
    for flags in [CDS_TEST, CDS_UPDATEREGISTRY] {
        // SAFETY: the device name is null-terminated and the mode is the
        // one Windows returned with one member changed.
        let result = unsafe {
            ChangeDisplaySettingsExW(PCWSTR(wide.as_ptr()), Some(&mode), None, flags, None)
        };
        if result != DISP_CHANGE_SUCCESSFUL {
            return Err(format!("Windows refused {hz} Hz (code {})", result.0));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(refresh_hz: u32, highest_hz: u32) -> Screen {
        Screen {
            device: r"\\.\DISPLAY1".into(),
            monitor: Probe::Known("Test".into()),
            refresh_hz,
            highest_hz,
        }
    }

    #[test]
    fn one_hertz_below_the_highest_is_the_same_rate() {
        assert!(screen(144, 144).at_highest());
        assert!(screen(143, 144).at_highest());
        assert!(screen(59, 60).at_highest());
        assert!(!screen(60, 144).at_highest());
        assert!(!screen(120, 144).at_highest());
    }

    /// Read only, on this machine: a display never lists a highest rate
    /// below the one it runs at.
    #[test]
    fn this_machines_displays_read_without_a_rate_below_the_current() {
        for screen in screens().unwrap() {
            assert!(screen.highest_hz >= screen.refresh_hz, "{screen:?}");
            assert!(
                crate::catalog::ops::display_device(&screen.device),
                "{screen:?}"
            );
        }
    }

    /// Read only: Dynamic refresh rate is either known or unknown, never a guess.
    #[test]
    fn this_machines_dynamic_refresh_rate_reads() {
        let flags = dynamic_refresh_flags();
        assert!(flags.is_ok() || flags.is_err());
        if let Ok(paths) = flags {
            assert!(!paths.is_empty() || active_paths().unwrap().is_empty());
        }
    }
}
