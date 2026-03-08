//! Fallback ELF symbol resolution for Linux.
//!
//! When `libloading`'s dlsym-based lookup fails (e.g. the symbol exists in
//! `.symtab` but not `.dynsym`), these helpers resolve the symbol by reading
//! the ELF binary from disk and scanning the full symbol table.

use crate::msg;
use crate::warn;

use std::sync::OnceLock;

/// Cached engine module info: (file path, load base address).
static ENGINE_MODULE: OnceLock<Option<(String, usize)>> = OnceLock::new();

/// Discover the engine module's file path and load base address via
/// `dl_iterate_phdr`, caching the result for subsequent lookups.
pub fn engine_module_info() -> Option<&'static (String, usize)> {
    ENGINE_MODULE
        .get_or_init(|| unsafe { discover_engine_module() })
        .as_ref()
}

/// Resolve an engine symbol through all available fallback strategies:
///
/// 1. `dlsym` via `dl_iterate_phdr` (works if the original `libloading`
///    handle missed the library under a different path)
/// 2. ELF `.symtab` parsing from disk (works even when the symbol was
///    stripped from `.dynsym`)
///
/// `mangled_name` includes the trailing null byte (as used by `libloading`).
/// Returns the raw runtime address on success.
pub unsafe fn resolve_engine_symbol(mangled_name: &[u8]) -> Option<usize> {
    let (path, base) = engine_module_info()?;

    // Strategy 1: dlsym with the correct mangled name
    if let Some(ptr) = try_dlsym(path, mangled_name) {
        return Some(ptr as usize);
    }

    // Strategy 2: ELF .symtab parsing from the file on disk
    let name_no_null = &mangled_name[..mangled_name.len().saturating_sub(1)];
    find_elf_symbol(path, name_no_null, *base)
}

// ---------------------------------------------------------------------------
// dl_iterate_phdr discovery
// ---------------------------------------------------------------------------

unsafe fn discover_engine_module() -> Option<(String, usize)> {
    use std::ffi::CStr;

    struct Found {
        base_addr: usize,
        path: String,
    }

    extern "C" fn callback(
        info: *mut libc::dl_phdr_info,
        _size: usize,
        data: *mut libc::c_void,
    ) -> libc::c_int {
        unsafe {
            let name_ptr = (*info).dlpi_name;
            if name_ptr.is_null() {
                return 0;
            }
            let name = match CStr::from_ptr(name_ptr).to_str() {
                Ok(s) => s,
                Err(_) => return 0,
            };
            if !name.contains("engine_srv") && !name.contains("engine.so") {
                return 0;
            }
            let out = &mut *(data as *mut Option<Found>);
            *out = Some(Found {
                base_addr: (*info).dlpi_addr as usize,
                path: name.to_string(),
            });
            1 // stop iteration
        }
    }

    let mut result: Option<Found> = None;
    libc::dl_iterate_phdr(
        Some(callback),
        &mut result as *mut _ as *mut libc::c_void,
    );

    let found = result?;
    msg!("dl_iterate_phdr: engine at '{}', base {:#x}", found.path, found.base_addr);
    Some((found.path, found.base_addr))
}

// ---------------------------------------------------------------------------
// dlsym fallback (still only finds .dynsym, but with a fresh handle)
// ---------------------------------------------------------------------------

unsafe fn try_dlsym(module_path: &str, mangled_name_with_null: &[u8]) -> Option<*mut libc::c_void> {
    use std::ffi::CString;

    let c_path = CString::new(module_path).ok()?;
    let handle = libc::dlopen(c_path.as_ptr(), libc::RTLD_NOW | libc::RTLD_NOLOAD);
    if handle.is_null() {
        return None;
    }

    // Strip the trailing null — CString adds its own.
    let name = &mangled_name_with_null[..mangled_name_with_null.len().saturating_sub(1)];
    let c_name = CString::new(name).ok()?;
    let sym = libc::dlsym(handle, c_name.as_ptr());
    if sym.is_null() {
        None
    } else {
        Some(sym)
    }
}

// ---------------------------------------------------------------------------
// ELF .symtab parsing
// ---------------------------------------------------------------------------

/// Resolve a symbol by parsing the ELF file's `.symtab` / `.dynsym` sections
/// directly from disk.  Returns the runtime address (`base_addr + st_value`).
///
/// `symbol_name` must NOT include a trailing null byte.
fn find_elf_symbol(path: &str, symbol_name: &[u8], base_addr: usize) -> Option<usize> {
    let data = match std::fs::read(path) {
        Ok(d) => d,
        Err(e) => {
            warn!("ELF fallback: failed to read {path}: {e}");
            return None;
        }
    };

    if data.len() < 16 || &data[0..4] != b"\x7fELF" {
        warn!("ELF fallback: not a valid ELF file: {path}");
        return None;
    }

    if data[5] != 1 {
        warn!("ELF fallback: big-endian ELF not supported");
        return None;
    }

    match data[4] {
        1 => find_symbol_elf32(&data, symbol_name, base_addr),
        2 => find_symbol_elf64(&data, symbol_name, base_addr),
        _ => {
            warn!("ELF fallback: unknown ELF class {}", data[4]);
            None
        }
    }
}

// -- Tiny LE readers --------------------------------------------------------

fn r16(data: &[u8], off: usize) -> Option<u16> {
    data.get(off..off + 2)?.try_into().ok().map(u16::from_le_bytes)
}
fn r32(data: &[u8], off: usize) -> Option<u32> {
    data.get(off..off + 4)?.try_into().ok().map(u32::from_le_bytes)
}
fn r64(data: &[u8], off: usize) -> Option<u64> {
    data.get(off..off + 8)?.try_into().ok().map(u64::from_le_bytes)
}

fn elf_sym_name<'a>(data: &'a [u8], strtab_off: usize, st_name: usize) -> &'a [u8] {
    let start = strtab_off + st_name;
    if start >= data.len() {
        return b"";
    }
    let end = data[start..]
        .iter()
        .position(|&b| b == 0)
        .map(|p| start + p)
        .unwrap_or(start);
    &data[start..end]
}

const SHT_SYMTAB: u32 = 2;
const SHT_DYNSYM: u32 = 11;

// -- ELF32 ------------------------------------------------------------------

fn find_symbol_elf32(data: &[u8], name: &[u8], base: usize) -> Option<usize> {
    // ELF32 header offsets
    let e_shoff = r32(data, 32)? as usize;
    let e_shentsz = r16(data, 46)? as usize;
    let e_shnum = r16(data, 48)? as usize;

    for i in 0..e_shnum {
        let sh = e_shoff + i * e_shentsz;
        let sh_type = r32(data, sh + 4)?;
        if sh_type != SHT_SYMTAB && sh_type != SHT_DYNSYM {
            continue;
        }

        // Elf32_Shdr layout
        let sh_offset = r32(data, sh + 16)? as usize;
        let sh_size = r32(data, sh + 20)? as usize;
        let sh_link = r32(data, sh + 24)? as usize;
        let sh_entsz = r32(data, sh + 36)? as usize;
        if sh_entsz == 0 {
            continue;
        }

        // Linked string table
        let strtab_sh = e_shoff + sh_link * e_shentsz;
        let strtab_off = r32(data, strtab_sh + 16)? as usize;

        for j in 0..(sh_size / sh_entsz) {
            let s = sh_offset + j * sh_entsz;
            // Elf32_Sym: st_name(4) st_value(4) st_size(4) st_info(1) st_other(1) st_shndx(2)
            let st_name = r32(data, s)? as usize;
            let st_value = r32(data, s + 4)? as usize;
            if st_value == 0 {
                continue;
            }
            if elf_sym_name(data, strtab_off, st_name) == name {
                return Some(base + st_value);
            }
        }
    }
    None
}

// -- ELF64 ------------------------------------------------------------------

fn find_symbol_elf64(data: &[u8], name: &[u8], base: usize) -> Option<usize> {
    // ELF64 header offsets
    let e_shoff = r64(data, 40)? as usize;
    let e_shentsz = r16(data, 58)? as usize;
    let e_shnum = r16(data, 60)? as usize;

    for i in 0..e_shnum {
        let sh = e_shoff + i * e_shentsz;
        let sh_type = r32(data, sh + 4)?;
        if sh_type != SHT_SYMTAB && sh_type != SHT_DYNSYM {
            continue;
        }

        // Elf64_Shdr layout
        let sh_offset = r64(data, sh + 24)? as usize;
        let sh_size = r64(data, sh + 32)? as usize;
        let sh_link = r32(data, sh + 40)? as usize;
        let sh_entsz = r64(data, sh + 56)? as usize;
        if sh_entsz == 0 {
            continue;
        }

        // Linked string table
        let strtab_sh = e_shoff + sh_link * e_shentsz;
        let strtab_off = r64(data, strtab_sh + 24)? as usize;

        for j in 0..(sh_size / sh_entsz) {
            let s = sh_offset + j * sh_entsz;
            // Elf64_Sym: st_name(4) st_info(1) st_other(1) st_shndx(2) st_value(8) st_size(8)
            let st_name = r32(data, s)? as usize;
            let st_value = r64(data, s + 8)? as usize;
            if st_value == 0 {
                continue;
            }
            if elf_sym_name(data, strtab_off, st_name) == name {
                return Some(base + st_value);
            }
        }
    }
    None
}
