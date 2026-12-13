//! A program's version information: the description Task Manager shows as
//! a startup app's name (15 §7).

use windows::core::PCWSTR;
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};

use super::{clean, from_wide, wide};

/// US English in Unicode, which most programs have when they have nothing
/// else.
const FALLBACK: (u16, u16) = (0x0409, 0x04B0);

fn query(block: &[u8], path: &str) -> Option<(*const u16, u32)> {
    let path = wide(path);
    let mut value = std::ptr::null_mut();
    let mut length = 0u32;
    // SAFETY: the block was filled by GetFileVersionInfoW; the returned
    // pointer points into it.
    let found = unsafe {
        VerQueryValueW(
            block.as_ptr().cast(),
            PCWSTR(path.as_ptr()),
            &mut value,
            &mut length,
        )
    };
    (found.as_bool() && !value.is_null() && length > 0).then_some((value.cast(), length))
}

/// The `FileDescription` of `program`, or `None` when it has none.
pub(crate) fn description(program: &str) -> Option<String> {
    let name = wide(program);
    // SAFETY: the name is null-terminated.
    let size = unsafe { GetFileVersionInfoSizeW(PCWSTR(name.as_ptr()), None) };
    if size == 0 {
        return None;
    }
    let mut block = vec![0u8; size as usize];
    // SAFETY: the buffer has the size the API reported.
    unsafe { GetFileVersionInfoW(PCWSTR(name.as_ptr()), None, size, block.as_mut_ptr().cast()) }
        .ok()?;
    let mut languages = vec![FALLBACK];
    if let Some((pointer, length)) = query(&block, r"\VarFileInfo\Translation") {
        // SAFETY: the translation table is `length` bytes of u16 pairs
        // inside `block`.
        let table = unsafe { std::slice::from_raw_parts(pointer, length as usize / 2) };
        languages.splice(0..0, table.as_chunks::<2>().0.iter().map(|&[l, c]| (l, c)));
    }
    languages.into_iter().find_map(|(language, codepage)| {
        let path = format!(r"\StringFileInfo\{language:04x}{codepage:04x}\FileDescription");
        let (pointer, length) = query(&block, &path)?;
        // SAFETY: a string value is `length` UTF-16 units inside `block`.
        let text = unsafe { std::slice::from_raw_parts(pointer, length as usize) };
        clean(&from_wide(text))
    })
}
