//! Targeted font-family lookup through the platform font service. It resolves family names to
//! font files without enumerating installed fonts. Implemented for Linux (fontconfig, loaded
//! with `dlopen` so there is no link-time dependency), macOS (CoreText) and Windows
//! (DirectWrite); other platforms resolve nothing and use the bundled default font.

use std::path::PathBuf;

/// Test-only hook: when set to `1` every lookup fails, as if no default family is installed.
pub const ENV_FORCE_LOOKUP_FAILURE: &str = "NUCE_TEST_FONT_LOOKUP_FAIL";

/// A family found by the platform font service.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// The family name as reported by the platform.
    pub family: String,
    /// The font file that provides it.
    pub path: PathBuf,
    /// Face index inside the file (for collections).
    pub index: u32,
    /// PostScript name of the exact face, when the platform reports it (used to pick the right
    /// face inside a collection such as `Menlo.ttc`).
    pub postscript: Option<String>,
}

/// Names the platform resolves to its own default (any match is accepted for these).
fn is_generic(name: &str) -> bool {
    matches!(name, "monospace" | "sans-serif" | "serif" | "system-ui")
}

/// The first of `families`, in order, that the platform font service can resolve.
pub fn lookup(families: &[String]) -> Option<Hit> {
    if std::env::var_os(ENV_FORCE_LOOKUP_FAILURE).is_some_and(|v| v == "1") {
        return None;
    }
    families
        .iter()
        .find_map(|f| platform::lookup_one(f, is_generic(f)))
}

#[cfg(target_os = "linux")]
mod platform {
    use std::ffi::{CStr, CString, c_char, c_int, c_void};
    use std::path::PathBuf;
    use std::sync::OnceLock;

    use libloading::{Library, Symbol};

    use super::Hit;

    type Pat = *mut c_void;
    type CreateFn = unsafe extern "C" fn() -> Pat;
    type DestroyFn = unsafe extern "C" fn(Pat);
    type AddStringFn = unsafe extern "C" fn(Pat, *const c_char, *const u8) -> c_int;
    type SubstFn = unsafe extern "C" fn(*mut c_void, Pat, c_int) -> c_int;
    type DefaultSubstFn = unsafe extern "C" fn(Pat);
    type MatchFn = unsafe extern "C" fn(*mut c_void, Pat, *mut c_int) -> Pat;
    type GetStringFn = unsafe extern "C" fn(Pat, *const c_char, c_int, *mut *const u8) -> c_int;
    type GetIntFn = unsafe extern "C" fn(Pat, *const c_char, c_int, *mut c_int) -> c_int;

    const FC_RESULT_MATCH: c_int = 0;
    const FC_MATCH_PATTERN: c_int = 0;

    struct Fc {
        // Keeps the library mapped for as long as the function pointers live.
        _lib: Library,
        create: CreateFn,
        destroy: DestroyFn,
        add_string: AddStringFn,
        substitute: SubstFn,
        default_substitute: DefaultSubstFn,
        font_match: MatchFn,
        get_string: GetStringFn,
        get_int: GetIntFn,
    }

    fn load() -> Option<Fc> {
        // SAFETY: loading libfontconfig runs its (trusted system library) initializers, and the
        // symbol types below match the documented fontconfig C API.
        unsafe {
            let lib = Library::new("libfontconfig.so.1").ok()?;
            macro_rules! sym {
                ($name:literal, $ty:ty) => {{
                    let s: Symbol<'_, $ty> = lib.get($name).ok()?;
                    *s
                }};
            }
            let create = sym!(b"FcPatternCreate\0", CreateFn);
            let destroy = sym!(b"FcPatternDestroy\0", DestroyFn);
            let add_string = sym!(b"FcPatternAddString\0", AddStringFn);
            let substitute = sym!(b"FcConfigSubstitute\0", SubstFn);
            let default_substitute = sym!(b"FcDefaultSubstitute\0", DefaultSubstFn);
            let font_match = sym!(b"FcFontMatch\0", MatchFn);
            let get_string = sym!(b"FcPatternGetString\0", GetStringFn);
            let get_int = sym!(b"FcPatternGetInteger\0", GetIntFn);
            Some(Fc {
                _lib: lib,
                create,
                destroy,
                add_string,
                substitute,
                default_substitute,
                font_match,
                get_string,
                get_int,
            })
        }
    }

    fn fc() -> Option<&'static Fc> {
        static FC: OnceLock<Option<Fc>> = OnceLock::new();
        FC.get_or_init(load).as_ref()
    }

    /// Frees a pattern on drop.
    struct Pattern<'a>(&'a Fc, Pat);

    impl Drop for Pattern<'_> {
        fn drop(&mut self) {
            // SAFETY: the pattern was created by fontconfig and is destroyed exactly once.
            unsafe { (self.0.destroy)(self.1) };
        }
    }

    impl Pattern<'_> {
        fn string(&self, object: &CStr, n: c_int) -> Option<String> {
            let mut out: *const u8 = std::ptr::null();
            // SAFETY: valid pattern; on a match fontconfig returns a NUL-terminated string
            // owned by the pattern, which we copy before the pattern is dropped.
            unsafe {
                if (self.0.get_string)(self.1, object.as_ptr(), n, &raw mut out) != FC_RESULT_MATCH
                    || out.is_null()
                {
                    return None;
                }
                Some(CStr::from_ptr(out.cast()).to_string_lossy().into_owned())
            }
        }
    }

    pub fn lookup_one(family: &str, generic: bool) -> Option<Hit> {
        let fc = fc()?;
        let name = CString::new(family).ok()?;
        // SAFETY: standard fontconfig match sequence; every pointer is checked and every
        // created pattern is wrapped in `Pattern`, which destroys it.
        unsafe {
            let query = (fc.create)();
            if query.is_null() {
                return None;
            }
            let query = Pattern(fc, query);
            if (fc.add_string)(query.1, c"family".as_ptr(), name.as_ptr().cast()) == 0 {
                return None;
            }
            (fc.substitute)(std::ptr::null_mut(), query.1, FC_MATCH_PATTERN);
            (fc.default_substitute)(query.1);
            let mut result: c_int = 0;
            let matched = (fc.font_match)(std::ptr::null_mut(), query.1, &raw mut result);
            if matched.is_null() {
                return None;
            }
            let matched = Pattern(fc, matched);
            // fontconfig always returns its closest font: for a concrete family name require
            // that the match really is that family.
            let mut found = None;
            for n in 0.. {
                let Some(candidate) = matched.string(c"family", n) else {
                    break;
                };
                if found.is_none() {
                    found = Some(candidate.clone());
                }
                if !generic && candidate.eq_ignore_ascii_case(family) {
                    found = Some(candidate);
                    break;
                }
                if generic {
                    break;
                }
            }
            let found = found?;
            if !generic && !found.eq_ignore_ascii_case(family) {
                return None;
            }
            let path = PathBuf::from(matched.string(c"file", 0)?);
            let mut index: c_int = 0;
            (fc.get_int)(matched.1, c"index".as_ptr(), 0, &raw mut index);
            Some(Hit {
                family: found,
                path,
                index: u32::try_from(index & 0xFFFF).unwrap_or(0),
                postscript: None,
            })
        }
    }
}

#[cfg(target_os = "macos")]
mod platform {
    use core_text::font::{self, CTFont, kCTFontSystemFontType};

    use super::Hit;

    fn hit(font: &CTFont) -> Option<Hit> {
        Some(Hit {
            family: font.family_name(),
            path: font.url()?.to_path()?,
            index: 0,
            postscript: Some(font.postscript_name()),
        })
    }

    /// CoreText never fails a by-name request (it substitutes), so a concrete family name is
    /// accepted only when the returned font's family really is that name. `system-ui` is the
    /// system UI font.
    pub fn lookup_one(family: &str, generic: bool) -> Option<Hit> {
        if family == "system-ui" {
            return hit(&font::new_ui_font_for_language(
                kCTFontSystemFontType,
                13.0,
                None,
            ));
        }
        let font = font::new_from_name(family, 13.0).ok()?;
        let found = hit(&font)?;
        (generic || found.family.eq_ignore_ascii_case(family)).then_some(found)
    }
}

#[cfg(windows)]
mod platform {
    use std::ffi::c_void;
    use std::path::PathBuf;

    use windows::Win32::Graphics::DirectWrite::{
        DWRITE_FACTORY_TYPE_SHARED, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL,
        DWRITE_FONT_WEIGHT_NORMAL, DWriteCreateFactory, IDWriteFactory, IDWriteLocalFontFileLoader,
    };
    use windows::core::{Interface, PCWSTR};

    use super::Hit;

    /// DirectWrite: look the family up in the system font collection (case-insensitive exact
    /// name), take its regular face and read the path of the file backing it. Generic CSS
    /// names are not DirectWrite families, so they never match.
    pub fn lookup_one(family: &str, _generic: bool) -> Option<Hit> {
        let wide: Vec<u16> = family.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: plain DirectWrite COM calls; every out-pointer is a local that lives for the
        // call, `wide` is NUL-terminated, and the reference key is only used while `file` lives.
        unsafe {
            let factory: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
            let mut collection = None;
            factory
                .GetSystemFontCollection(&raw mut collection, false)
                .ok()?;
            let collection = collection?;
            let mut index = 0u32;
            let mut exists = windows::core::BOOL(0);
            collection
                .FindFamilyName(PCWSTR(wide.as_ptr()), &raw mut index, &raw mut exists)
                .ok()?;
            if !exists.as_bool() {
                return None;
            }
            let font = collection
                .GetFontFamily(index)
                .ok()?
                .GetFirstMatchingFont(
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_FONT_STRETCH_NORMAL,
                    DWRITE_FONT_STYLE_NORMAL,
                )
                .ok()?;
            let face = font.CreateFontFace().ok()?;
            let mut count = 0u32;
            face.GetFiles(&raw mut count, None).ok()?;
            let mut files = vec![None; count as usize];
            face.GetFiles(&raw mut count, Some(files.as_mut_ptr()))
                .ok()?;
            let file = files.first()?.as_ref()?;
            let loader = file.GetLoader().ok()?;
            let local: IDWriteLocalFontFileLoader = loader.cast().ok()?;
            let mut key: *mut c_void = std::ptr::null_mut();
            let mut key_size = 0u32;
            file.GetReferenceKey(&raw mut key, &raw mut key_size).ok()?;
            let len = local
                .GetFilePathLengthFromKey(key.cast_const(), key_size)
                .ok()?;
            let mut buf = vec![0u16; len as usize + 1];
            local
                .GetFilePathFromKey(key.cast_const(), key_size, &mut buf)
                .ok()?;
            buf.truncate(len as usize);
            Some(Hit {
                family: family.to_owned(),
                path: PathBuf::from(String::from_utf16_lossy(&buf)),
                index: face.GetIndex(),
                postscript: None,
            })
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
mod platform {
    use super::Hit;

    /// No targeted lookup implemented on this platform yet: callers use the bundled font.
    pub fn lookup_one(_family: &str, _generic: bool) -> Option<Hit> {
        None
    }
}
