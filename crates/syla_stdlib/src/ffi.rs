//! Zero-dependency dynamic C ABI shared-library loader and call dispatcher.

use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_void};
use std::sync::{Mutex, OnceLock};

use crate::Value;

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryA(lp_lib_file_name: *const u8) -> *mut c_void;
    fn GetModuleHandleA(lp_module_name: *const u8) -> *mut c_void;
    fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const u8) -> *mut c_void;
    fn FreeLibrary(h_lib_module: *mut c_void) -> i32;
}

#[cfg(unix)]
#[cfg_attr(target_os = "linux", link(name = "dl"))]
unsafe extern "C" {
    fn dlopen(filename: *const c_char, flags: i32) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dlclose(handle: *mut c_void) -> i32;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FfiType {
    Int,
    Float,
    Bool,
    Str,
    Unit,
}

impl FfiType {
    fn parse(name: &str, allow_unit: bool) -> Result<Self, String> {
        match name {
            "Integer" | "Int" | "i64" | "Handle" => Ok(FfiType::Int),
            "Float" | "f64" => Ok(FfiType::Float),
            "Boolean" | "Bool" | "bool" => Ok(FfiType::Bool),
            "String" | "Text" | "str" => Ok(FfiType::Str),
            "Unit" | "()" if allow_unit => Ok(FfiType::Unit),
            other => Err(format!(
                "Unsupported FFI C-ABI type `{}`; supported types are Integer, Float, Boolean, Text/String{}",
                other,
                if allow_unit { ", Unit" } else { "" }
            )),
        }
    }
}

static LIB_CACHE: OnceLock<Mutex<HashMap<String, usize>>> = OnceLock::new();

fn lib_cache() -> &'static Mutex<HashMap<String, usize>> {
    LIB_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn load_symbol(lib: Option<&str>, sym_name: &str) -> Result<*const c_void, String> {
    let cache_key = lib.unwrap_or("<process>").to_string();
    let handle_addr = {
        let mut guard = lib_cache().lock().unwrap();
        if let Some(&addr) = guard.get(&cache_key) {
            addr
        } else {
            let addr = open_library(lib)?;
            guard.insert(cache_key, addr);
            addr
        }
    };
    let c_sym = CString::new(sym_name)
        .map_err(|_| format!("Invalid NUL byte in FFI symbol `{}`", sym_name))?;
    let handle = handle_addr as *mut c_void;
    #[cfg(windows)]
    let sym = unsafe { GetProcAddress(handle, c_sym.as_ptr() as *const u8) };
    #[cfg(unix)]
    let sym = unsafe { dlsym(handle, c_sym.as_ptr()) };

    if sym.is_null() {
        return Err(format!(
            "FFI symbol `{}` not found in `{}`",
            sym_name,
            lib.unwrap_or("<process>")
        ));
    }
    Ok(sym as *const c_void)
}

fn open_library(lib: Option<&str>) -> Result<usize, String> {
    match lib {
        None => {
            #[cfg(windows)]
            let handle = unsafe { GetModuleHandleA(std::ptr::null()) };
            #[cfg(unix)]
            let handle = unsafe { dlopen(std::ptr::null(), 1 /* RTLD_LAZY */) };
            if handle.is_null() {
                return Err("Failed to open current process handle for FFI lookup".into());
            }
            Ok(handle as usize)
        }
        Some(path) => {
            let c_path = CString::new(path)
                .map_err(|_| format!("Invalid NUL byte in FFI library path `{}`", path))?;
            #[cfg(windows)]
            let handle = unsafe { LoadLibraryA(c_path.as_ptr() as *const u8) };
            #[cfg(unix)]
            let handle = unsafe { dlopen(c_path.as_ptr(), 1 /* RTLD_LAZY */) };
            if handle.is_null() {
                return Err(format!("Failed to load FFI shared library `{}`", path));
            }
            Ok(handle as usize)
        }
    }
}

/// Explicitly unloads a previously cached FFI library handle (if loaded by path).
pub fn unload_library(lib: &str) {
    let mut guard = lib_cache().lock().unwrap();
    if let Some(addr) = guard.remove(lib) {
        let handle = addr as *mut c_void;
        if !handle.is_null() {
            #[cfg(windows)]
            unsafe {
                let _ = FreeLibrary(handle);
            }
            #[cfg(unix)]
            unsafe {
                let _ = dlclose(handle);
            }
        }
    }
}

fn extract_c_arg(
    val: &Value,
    expected: FfiType,
    cstrs: &mut Vec<CString>,
) -> Result<RawArg, String> {
    match (expected, val) {
        (FfiType::Int, Value::Int(i)) => Ok(RawArg { i: *i, f: 0.0, b: false, p: std::ptr::null() }),
        (FfiType::Float, Value::Float(f)) => Ok(RawArg { i: 0, f: *f, b: false, p: std::ptr::null() }),
        (FfiType::Float, Value::Int(i)) => Ok(RawArg { i: 0, f: *i as f64, b: false, p: std::ptr::null() }),
        (FfiType::Bool, Value::Bool(b)) => Ok(RawArg { i: 0, f: 0.0, b: *b, p: std::ptr::null() }),
        (FfiType::Str, Value::String(s)) => {
            let cs = CString::new(s.as_str())
                .map_err(|_| "FFI Text argument contains embedded NUL byte".to_string())?;
            let p = cs.as_ptr();
            cstrs.push(cs);
            Ok(RawArg { i: 0, f: 0.0, b: false, p })
        }
        _ => Err(format!(
            "FFI argument type mismatch: expected {:?}, found `{}`",
            expected,
            val.type_name()
        )),
    }
}

#[derive(Clone, Copy)]
struct RawArg {
    i: i64,
    f: f64,
    b: bool,
    p: *const c_char,
}

unsafe fn read_c_str(ptr: *const c_char) -> String {
    if ptr.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned()
    }
}

macro_rules! ffi_call_ret {
    ($sym:expr, $ret:expr, ( $($arg_ty:ty),* ), ( $($arg_val:expr),* )) => {{
        match $ret {
            FfiType::Int => {
                let func: unsafe extern "C" fn($($arg_ty),*) -> i64 =
                    unsafe { std::mem::transmute($sym) };
                Ok(Value::Int(unsafe { func($($arg_val),*) }))
            }
            FfiType::Float => {
                let func: unsafe extern "C" fn($($arg_ty),*) -> f64 =
                    unsafe { std::mem::transmute($sym) };
                Ok(Value::Float(unsafe { func($($arg_val),*) }))
            }
            FfiType::Bool => {
                let func: unsafe extern "C" fn($($arg_ty),*) -> bool =
                    unsafe { std::mem::transmute($sym) };
                Ok(Value::Bool(unsafe { func($($arg_val),*) }))
            }
            FfiType::Str => {
                let func: unsafe extern "C" fn($($arg_ty),*) -> *const c_char =
                    unsafe { std::mem::transmute($sym) };
                let ptr = unsafe { func($($arg_val),*) };
                Ok(Value::String(unsafe { read_c_str(ptr) }))
            }
            FfiType::Unit => {
                let func: unsafe extern "C" fn($($arg_ty),*) =
                    unsafe { std::mem::transmute($sym) };
                unsafe { func($($arg_val),*) };
                Ok(Value::Unit)
            }
        }
    }};
}

macro_rules! ffi_dispatch_3 {
    ($sym:expr, $ret:expr, $k0:expr, $k1:expr, $k2:expr, $a0:expr, $a1:expr, $a2:expr) => {{
        macro_rules! step1 {
            ($t0:ty, $v0:expr) => {{
                macro_rules! step2 {
                    ($t1:ty, $v1:expr) => {{
                        match $k2 {
                            FfiType::Int => ffi_call_ret!($sym, $ret, ($t0, $t1, i64), ($v0, $v1, $a2.i)),
                            FfiType::Float => ffi_call_ret!($sym, $ret, ($t0, $t1, f64), ($v0, $v1, $a2.f)),
                            FfiType::Bool => ffi_call_ret!($sym, $ret, ($t0, $t1, bool), ($v0, $v1, $a2.b)),
                            FfiType::Str => ffi_call_ret!($sym, $ret, ($t0, $t1, *const c_char), ($v0, $v1, $a2.p)),
                            FfiType::Unit => unreachable!(),
                        }
                    }};
                }
                match $k1 {
                    FfiType::Int => step2!(i64, $a1.i),
                    FfiType::Float => step2!(f64, $a1.f),
                    FfiType::Bool => step2!(bool, $a1.b),
                    FfiType::Str => step2!(*const c_char, $a1.p),
                    FfiType::Unit => unreachable!(),
                }
            }};
        }
        match $k0 {
            FfiType::Int => step1!(i64, $a0.i),
            FfiType::Float => step1!(f64, $a0.f),
            FfiType::Bool => step1!(bool, $a0.b),
            FfiType::Str => step1!(*const c_char, $a0.p),
            FfiType::Unit => unreachable!(),
        }
    }};
}

/// Calls a dynamically loaded C-ABI foreign function.
pub fn call_c_extern(
    sym_name: &str,
    lib: Option<&str>,
    param_types: &[String],
    ret_type: &str,
    args: &[Value],
) -> Result<Value, String> {
    if param_types.len() != args.len() {
        return Err(format!(
            "FFI function `{}` expects {} argument(s), got {}",
            sym_name,
            param_types.len(),
            args.len()
        ));
    }
    // A `Bytes` parameter is one logical argument that expands to a borrowed
    // pointer plus a length. The VM dispatcher is arity-compositional and cannot
    // perform that expansion, so it refuses explicitly instead of passing the
    // buffer's address as an integer word.
    if param_types.iter().any(|p| p == "Bytes") {
        return Err(format!(
            "FFI function `{}` takes a borrowed `Bytes` span, which the VM dispatcher does not support; build with `--target native`",
            sym_name
        ));
    }
    let sym = load_symbol(lib, sym_name)?;
    let ret = FfiType::parse(ret_type, true)?;
    let mut kinds = Vec::with_capacity(param_types.len());
    for pt in param_types {
        kinds.push(FfiType::parse(pt, false)?);
    }
    let mut cstrs = Vec::new();
    let mut raw = Vec::with_capacity(args.len());
    for (val, &kind) in args.iter().zip(kinds.iter()) {
        raw.push(extract_c_arg(val, kind, &mut cstrs)?);
    }

    match kinds.as_slice() {
        [] => ffi_call_ret!(sym, ret, (), ()),
        [k0] => match k0 {
            FfiType::Int => ffi_call_ret!(sym, ret, (i64), (raw[0].i)),
            FfiType::Float => ffi_call_ret!(sym, ret, (f64), (raw[0].f)),
            FfiType::Bool => ffi_call_ret!(sym, ret, (bool), (raw[0].b)),
            FfiType::Str => ffi_call_ret!(sym, ret, (*const c_char), (raw[0].p)),
            FfiType::Unit => unreachable!(),
        },
        [k0, k1] => match (k0, k1) {
            (FfiType::Int, FfiType::Int) => ffi_call_ret!(sym, ret, (i64, i64), (raw[0].i, raw[1].i)),
            (FfiType::Int, FfiType::Float) => ffi_call_ret!(sym, ret, (i64, f64), (raw[0].i, raw[1].f)),
            (FfiType::Int, FfiType::Bool) => ffi_call_ret!(sym, ret, (i64, bool), (raw[0].i, raw[1].b)),
            (FfiType::Int, FfiType::Str) => ffi_call_ret!(sym, ret, (i64, *const c_char), (raw[0].i, raw[1].p)),
            (FfiType::Float, FfiType::Int) => ffi_call_ret!(sym, ret, (f64, i64), (raw[0].f, raw[1].i)),
            (FfiType::Float, FfiType::Float) => ffi_call_ret!(sym, ret, (f64, f64), (raw[0].f, raw[1].f)),
            (FfiType::Float, FfiType::Bool) => ffi_call_ret!(sym, ret, (f64, bool), (raw[0].f, raw[1].b)),
            (FfiType::Float, FfiType::Str) => ffi_call_ret!(sym, ret, (f64, *const c_char), (raw[0].f, raw[1].p)),
            (FfiType::Bool, FfiType::Int) => ffi_call_ret!(sym, ret, (bool, i64), (raw[0].b, raw[1].i)),
            (FfiType::Bool, FfiType::Float) => ffi_call_ret!(sym, ret, (bool, f64), (raw[0].b, raw[1].f)),
            (FfiType::Bool, FfiType::Bool) => ffi_call_ret!(sym, ret, (bool, bool), (raw[0].b, raw[1].b)),
            (FfiType::Bool, FfiType::Str) => ffi_call_ret!(sym, ret, (bool, *const c_char), (raw[0].b, raw[1].p)),
            (FfiType::Str, FfiType::Int) => ffi_call_ret!(sym, ret, (*const c_char, i64), (raw[0].p, raw[1].i)),
            (FfiType::Str, FfiType::Float) => ffi_call_ret!(sym, ret, (*const c_char, f64), (raw[0].p, raw[1].f)),
            (FfiType::Str, FfiType::Bool) => ffi_call_ret!(sym, ret, (*const c_char, bool), (raw[0].p, raw[1].b)),
            (FfiType::Str, FfiType::Str) => ffi_call_ret!(sym, ret, (*const c_char, *const c_char), (raw[0].p, raw[1].p)),
            _ => unreachable!(),
        },
        [k0, k1, k2] => ffi_dispatch_3!(sym, ret, k0, k1, k2, raw[0], raw[1], raw[2]),
        [FfiType::Int, FfiType::Int, FfiType::Int, FfiType::Int] => {
            ffi_call_ret!(sym, ret, (i64, i64, i64, i64), (raw[0].i, raw[1].i, raw[2].i, raw[3].i))
        }
        [FfiType::Float, FfiType::Float, FfiType::Float, FfiType::Float] => {
            ffi_call_ret!(sym, ret, (f64, f64, f64, f64), (raw[0].f, raw[1].f, raw[2].f, raw[3].f))
        }
        [FfiType::Bool, FfiType::Bool, FfiType::Bool, FfiType::Bool] => {
            ffi_call_ret!(sym, ret, (bool, bool, bool, bool), (raw[0].b, raw[1].b, raw[2].b, raw[3].b))
        }
        [FfiType::Str, FfiType::Str, FfiType::Str, FfiType::Str] => {
            ffi_call_ret!(sym, ret, (*const c_char, *const c_char, *const c_char, *const c_char), (raw[0].p, raw[1].p, raw[2].p, raw[3].p))
        }
        _ => Err(format!(
            "FFI VM call `{}` with {} arguments requires `syla build --target native`",
            sym_name,
            args.len()
        )),
    }
}
