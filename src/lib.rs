//! pwd — print the full filename of the current working directory.
//!
//! Faithful port of GNU coreutils 9.4 `src/pwd.c`: logical ($PWD)
//! and physical getcwd paths, the robust_getcwd walk-up fallback,
//! and getopt_long("LP") option handling.

use std::os::unix::ffi::OsStrExt;

// ------------------------------------------------------------------
// diagnostics / quoting (same engine as SigmaOS-stty)
// ------------------------------------------------------------------

fn progname() -> Vec<u8> {
    std::env::args_os()
        .next()
        .map(|a| a.as_os_str().as_bytes().to_vec())
        .unwrap_or_else(|| b"stdbuf".to_vec())
}

fn progname_str() -> String {
    String::from_utf8_lossy(&progname()).into_owned()
}

fn err_str(e: i32) -> String {
    unsafe {
        let p = libc::strerror(e);
        if p.is_null() {
            return format!("Unknown error {e}");
        }
        std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()
    }
}

/// error(status, errno, fmt): "{prog}: {msg}" + optional ": {err}".
pub fn error_msg(msg: &str, err: Option<i32>) -> String {
    match err {
        Some(e) if e != 0 => format!("{}: {}: {}", progname_str(), msg, err_str(e)),
        _ => format!("{}: {}", progname_str(), msg),
    }
}

/// quotef: shell_escape (quote only when needed).
pub fn quotef(s: &[u8]) -> String {
    let needs = s.iter().any(|&b| {
        !(b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'_' | b'-' | b'.' | b'/' | b':' | b'@' | b'%' | b'+' | b',' | b'='
            ))
    });
    if !needs && !s.is_empty() {
        return String::from_utf8_lossy(s).into_owned();
    }
    quoteaf(s)
}

// ------------------------------------------------------------------
// quotearg (locale / shell-escape styles) — same engine as siblings
// ------------------------------------------------------------------

fn utf8_locale() -> bool {
    use std::sync::OnceLock;
    static CACHE: OnceLock<bool> = OnceLock::new();
    *CACHE.get_or_init(|| unsafe {
        libc::setlocale(libc::LC_ALL, b"\0".as_ptr() as *const libc::c_char);
        let cs = libc::nl_langinfo(libc::CODESET);
        if cs.is_null() {
            return false;
        }
        let s = std::ffi::CStr::from_ptr(cs).to_string_lossy();
        s.eq_ignore_ascii_case("UTF-8") || s.eq_ignore_ascii_case("UTF8")
    })
}

fn utf8_decode(b: &[u8]) -> Option<(char, usize)> {
    let b0 = *b.first()?;
    if b0 < 0x80 {
        return Some((b0 as char, 1));
    }
    let (cp, len) = if b0 & 0xe0 == 0xc0 {
        (b0 as u32 & 0x1f, 2)
    } else if b0 & 0xf0 == 0xe0 {
        (b0 as u32 & 0x0f, 3)
    } else if b0 & 0xf8 == 0xf0 {
        (b0 as u32 & 0x07, 4)
    } else if b0 & 0xfc == 0xf8 {
        (b0 as u32 & 0x03, 5)
    } else if b0 & 0xfe == 0xfc {
        (b0 as u32 & 0x01, 6)
    } else {
        return None;
    };
    if b.len() < len {
        return None;
    }
    let mut cp = cp;
    for &x in &b[1..len] {
        if x & 0xc0 != 0x80 {
            return None;
        }
        cp = (cp << 6) | (x as u32 & 0x3f);
    }
    let min = match len {
        2 => 0x80,
        3 => 0x800,
        4 => 0x10000,
        5 => 0x200000,
        _ => 0x4000000,
    };
    if cp < min || cp > 0x7fffffff || (0xd800..=0xdfff).contains(&cp) {
        return None;
    }
    char::from_u32(cp).map(|c| (c, len))
}

/// locale_quoting_style via quote(): ‘x’ in UTF-8 locales, 'x' otherwise.
pub fn quote(s: &[u8]) -> String {
    let utf8 = utf8_locale();
    let (l, r) = if utf8 {
        ('\u{2018}', '\u{2019}')
    } else {
        ('\'', '\'')
    };
    let mut out = String::new();
    out.push(l);
    let mut i = 0usize;
    while i < s.len() {
        let b = s[i];
        match b {
            0x07 => out.push_str("\\a"),
            0x08 => out.push_str("\\b"),
            b'\t' => out.push_str("\\t"),
            b'\n' => out.push_str("\\n"),
            0x0b => out.push_str("\\v"),
            0x0c => out.push_str("\\f"),
            b'\r' => out.push_str("\\r"),
            b'\\' => out.push_str("\\\\"),
            0x20..=0x7e => out.push(b as char),
            _ => {
                if utf8 {
                    if let Some((ch, len)) = utf8_decode(&s[i..]) {
                        if len > 1 && !ch.is_control() {
                            out.push(ch);
                            i += len;
                            continue;
                        }
                    }
                }
                out.push_str(&format!("\\{:03o}", b));
            }
        }
        i += 1;
    }
    out.push(r);
    out
}

/// shell_escape_always_quoting_style via quoteaf().
pub fn quoteaf(s: &[u8]) -> String {
    let utf8 = utf8_locale();
    let printable = |b: u8| (0x20..=0x7e).contains(&b);
    let mut needs_ansi = false;
    let mut i = 0usize;
    while i < s.len() {
        let b = s[i];
        if printable(b) && b != b'\'' {
            i += 1;
            continue;
        }
        if utf8 && b >= 0x80 {
            if let Some((ch, len)) = utf8_decode(&s[i..]) {
                if len > 1 && !ch.is_control() {
                    i += len;
                    continue;
                }
            }
        }
        if b == b'\'' {
            i += 1;
            continue;
        }
        needs_ansi = true;
        break;
    }
    if !needs_ansi {
        let has_squote = s.contains(&b'\'');
        let has_dq_special = s
            .iter()
            .any(|&b| matches!(b, b'"' | b'$' | b'`' | b'\\' | b'!'));
        if has_squote && !has_dq_special {
            let mut out = String::from("\"");
            for &b in s {
                match b {
                    b'"' | b'$' | b'`' | b'\\' | b'!' => {
                        out.push('\\');
                        out.push(b as char);
                    }
                    _ => out.push(b as char),
                }
            }
            out.push('"');
            return out;
        }
        let mut out = String::from("'");
        for &b in s {
            if b == b'\'' {
                out.push_str("'\\''");
            } else {
                out.push(b as char);
            }
        }
        out.push('\'');
        return out;
    }
    let ansi_escape = |out: &mut String, b: u8| match b {
        0x07 => out.push_str("\\a"),
        0x08 => out.push_str("\\b"),
        b'\t' => out.push_str("\\t"),
        b'\n' => out.push_str("\\n"),
        0x0b => out.push_str("\\v"),
        0x0c => out.push_str("\\f"),
        b'\r' => out.push_str("\\r"),
        b'\\' => out.push_str("\\\\"),
        b'\'' => out.push_str("\\'"),
        _ => out.push_str(&format!("\\{:03o}", b)),
    };
    let mut out = String::new();
    let mut i = 0usize;
    while i < s.len() {
        let b = s[i];
        let simple = printable(b)
            || b == b'\''
            || (utf8
                && b >= 0x80
                && utf8_decode(&s[i..])
                    .map(|(ch, _)| !ch.is_control())
                    .unwrap_or(false));
        if simple {
            let mut j = i;
            while j < s.len() {
                let b2 = s[j];
                let ok = printable(b2)
                    || b2 == b'\''
                    || (utf8
                        && b2 >= 0x80
                        && utf8_decode(&s[j..])
                            .map(|(ch, len)| !ch.is_control() && len > 1)
                            .unwrap_or(false));
                if !ok {
                    break;
                }
                if b2 >= 0x80 {
                    if let Some((_, l)) = utf8_decode(&s[j..]) {
                        j += l;
                    } else {
                        j += 1;
                    }
                } else {
                    j += 1;
                }
            }
            if i == 0 {
                out.push('\'');
            }
            let start = i;
            i = j;
            out.push('\'');
            out.push_str(&String::from_utf8_lossy(&s[start..i]));
            out.push('\'');
            continue;
        }
        out.push_str("$'");
        ansi_escape(&mut out, b);
        i += 1;
        while i < s.len() {
            let b2 = s[i];
            let is_simple = printable(b2)
                || b2 == b'\''
                || (utf8
                    && b2 >= 0x80
                    && utf8_decode(&s[i..])
                        .map(|(ch, _)| !ch.is_control())
                        .unwrap_or(false));
            if is_simple {
                break;
            }
            ansi_escape(&mut out, b2);
            i += 1;
        }
    }
    out
}

// ------------------------------------------------------------------
// libstdbuf.so — LD_PRELOAD constructor (port of src/libstdbuf.c)
// ------------------------------------------------------------------

unsafe extern "C" {
    static stdin: *mut libc::FILE;
    static stdout: *mut libc::FILE;
    static stderr: *mut libc::FILE;
    fn strtoumax(
        nptr: *const libc::c_char,
        endptr: *mut *mut libc::c_char,
        base: libc::c_int,
    ) -> u64;
    fn setvbuf(
        stream: *mut libc::FILE,
        buf: *mut libc::c_char,
        mode: libc::c_int,
        size: usize,
    ) -> libc::c_int;
    fn malloc(size: usize) -> *mut libc::c_void;
    fn free(ptr: *mut libc::c_void);
    fn getenv(name: *const libc::c_char) -> *mut libc::c_char;
    fn putenv(string: *mut libc::c_char) -> libc::c_int;
    fn fileno(stream: *mut libc::FILE) -> libc::c_int;
    fn fprintf(stream: *mut libc::FILE, format: *const libc::c_char, ...) -> libc::c_int;
}

#[used]
#[link_section = ".init_array"]
static STDBUF_CTOR: extern "C" fn() = stdbuf_ctor;

extern "C" fn stdbuf_ctor() {
    unsafe { stdbuf_init() }
}

unsafe fn cstr_first(p: *const libc::c_char) -> u8 {
    if p.is_null() || *p == 0 {
        return 0;
    }
    *p as u8
}

fn fileno_to_name(fd: libc::c_int) -> &'static [u8] {
    match fd {
        0 => b"stdin\0",
        1 => b"stdout\0",
        2 => b"stderr\0",
        _ => b"unknown\0",
    }
}

/// apply_mode: _IONBF=2, _IOLBF=1, _IOFBF=0 (glibc values).
unsafe fn apply_mode(stream: *mut libc::FILE, mode: *const libc::c_char) {
    let first = cstr_first(mode);
    let (setvbuf_mode, size) = if first == b'0' {
        (2usize, 0u64) // _IONBF
    } else if first == b'L' {
        (1usize, 0u64) // _IOLBF
    } else {
        let mut end: *mut libc::c_char = std::ptr::null_mut();
        let size = strtoumax(mode, &mut end, 10);
        if size == 0 || std::ptr::eq(end, mode as *mut libc::c_char) || *end != 0 {
            let m = std::ffi::CStr::from_ptr(mode);
            let name = fileno_to_name(fileno(stream));
            fprintf(
                stderr,
                b"invalid buffering mode %s for %s\n\0".as_ptr() as *const libc::c_char,
                m.as_ptr(),
                name.as_ptr() as *const libc::c_char,
            );
            return;
        }
        (0usize, size) // _IOFBF
    };

    let mut buf: *mut libc::c_char = std::ptr::null_mut();
    if first != b'0' && first != b'L' {
        buf = malloc(size as usize) as *mut libc::c_char;
        if buf.is_null() {
            let msg = format!("failed to allocate a {} byte stdio buffer\n", size);
            fprintf(
                stderr,
                b"%s\0".as_ptr() as *const libc::c_char,
                msg.as_ptr() as *const libc::c_char,
            );
            return;
        }
    }
    if setvbuf(stream, buf, setvbuf_mode as libc::c_int, size as usize) != 0 {
        let m = std::ffi::CStr::from_ptr(mode);
        let name = fileno_to_name(fileno(stream));
        fprintf(
            stderr,
            b"could not set buffering of %s to mode %s\n\0".as_ptr() as *const libc::c_char,
            name.as_ptr() as *const libc::c_char,
            m.as_ptr(),
        );
        free(buf as *mut libc::c_void);
    }
}

unsafe fn getenv_c(name: &str) -> *mut libc::c_char {
    let c = CString::new(name).unwrap();
    getenv(c.as_ptr())
}

unsafe fn stdbuf_init() {
    let e = getenv_c("_STDBUF_E");
    let i = getenv_c("_STDBUF_I");
    let o = getenv_c("_STDBUF_O");
    // GNU order: E, I, O (stderr first so errors are visible)
    if !e.is_null() {
        apply_mode(stderr, e);
    }
    if !i.is_null() {
        apply_mode(stdin, i);
    }
    if !o.is_null() {
        apply_mode(stdout, o);
    }
}

// ------------------------------------------------------------------
// stdbuf — faithful port of GNU coreutils 9.4 src/stdbuf.c
// ------------------------------------------------------------------

use std::ffi::CString;
use std::os::unix::process::CommandExt;

const EXIT_CANCELED: i32 = 125;
const EXIT_CANNOT_INVOKE: i32 = 126;
const EXIT_ENOENT: i32 = 127;

/// gnulib c_isspace: ASCII whitespace only.
fn c_isspace(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

fn errno() -> i32 {
    unsafe { *libc::__errno_location() }
}

fn set_errno(e: i32) {
    unsafe { *libc::__errno_location() = e };
}

// ---- gnulib xstrtoumax (base 10, unsigned) -------------------------

const L_OK: u32 = 0;
const L_INVALID: u32 = 1;
const L_INVALID_SUFFIX_CHAR: u32 = 2;
const L_OVERFLOW: u32 = 4;

/// gnulib xstrtoumax(str, NULL, 10, &tmp, "EGkKMPQRTYZ0").
/// Returns (value, err_bits). err_bits is L_* bitmask.
fn xstrtoumax10(s: &[u8]) -> (u64, u32) {
    // unsigned types reject a leading '-' after isspace
    let mut q = 0usize;
    while q < s.len() && c_isspace(s[q]) {
        q += 1;
    }
    if q < s.len() && s[q] == b'-' {
        return (0, L_INVALID);
    }
    // strtoumax base 10: endptr == nptr when no digits are consumed
    let mut p = 0usize;
    while p < s.len() && c_isspace(s[p]) {
        p += 1;
    }
    if p < s.len() && (s[p] == b'+' || s[p] == b'-') {
        p += 1;
    }
    let dstart = p;
    let mut tmp: u64 = 0;
    let mut overflow = false;
    while p < s.len() && s[p].is_ascii_digit() {
        let d = (s[p] - b'0') as u64;
        match tmp.checked_mul(10).and_then(|x| x.checked_add(d)) {
            Some(n) => tmp = n,
            None => {
                overflow = true;
                tmp = u64::MAX;
            }
        }
        p += 1;
    }
    // ptr = endptr offset; 0 means "no conversion" (endptr==nptr)
    let ptr = if p == dstart { 0 } else { p };
    let mut err = L_OK;
    if ptr == 0 {
        // empty number: valid only if first char is a suffix → value 1
        if s.is_empty() || !b"EGkKMPQRTYZ0".contains(&s[0]) {
            return (0, L_INVALID);
        }
        tmp = 1;
    } else if overflow {
        err |= L_OVERFLOW;
        // strtoumax side effect on overflow
        set_errno(libc::ERANGE);
    }
    if ptr >= s.len() {
        return (tmp, err);
    }
    let c = s[ptr];
    if !b"EGkKMPQRTYZ0".contains(&c) {
        return (tmp, err | L_INVALID_SUFFIX_CHAR);
    }
    // '0' in valid_suffixes enables B/iB second-suffix handling
    let mut xbase: u64 = 1024;
    let mut suffixes = 1usize;
    match s.get(ptr + 1) {
        Some(&b'i') if s.get(ptr + 2) == Some(&b'B') => suffixes += 2,
        Some(&b'B') | Some(&b'D') => {
            xbase = 1000;
            suffixes += 1;
        }
        _ => {}
    }
    let scale = |tmp: &mut u64, f: u64| -> u32 {
        match tmp.checked_mul(f) {
            Some(v) => {
                *tmp = v;
                0
            }
            None => {
                *tmp = u64::MAX;
                L_OVERFLOW
            }
        }
    };
    let mut ovf = 0u32;
    for _ in 0..match c {
        b'E' => 6,
        b'G' => 3,
        b'k' | b'K' => 1,
        b'M' => 2,
        b'P' => 5,
        b'Q' => 10,
        b'R' => 9,
        b'T' => 4,
        b'Y' => 8,
        b'Z' => 7,
        _ => return (tmp, err | L_INVALID_SUFFIX_CHAR),
    } {
        ovf |= scale(&mut tmp, xbase);
    }
    err |= ovf;
    let newptr = ptr + suffixes;
    if newptr < s.len() {
        err |= L_INVALID_SUFFIX_CHAR;
    }
    (tmp, err)
}

/// parse_size from stdbuf.c: returns Ok(size) or Err(errno-to-report).
fn parse_size(s: &[u8]) -> Result<u64, i32> {
    let (tmp, err) = xstrtoumax10(s);
    // gnulib: e==LONGINT_OK && SIZE_MAX<tmp → OVERFLOW (64-bit: impossible)
    let e = err;
    if e == L_OK {
        set_errno(0);
        return Ok(tmp);
    }
    if e == L_OVERFLOW {
        set_errno(libc::EOVERFLOW);
    }
    // other errors: errno left as strtoumax/xstrtol left it
    Err(errno())
}

// ---- option parsing: getopt_long("+i:o:e:") ------------------------

#[derive(Debug, Default)]
struct Mode {
    optc: u8,
    optarg: Option<Vec<u8>>,
    size: u64,
}

#[derive(Debug)]
struct Opts {
    modes: [Mode; 3], // indexed by fileno: 0=stdin(i),1=stdout(o),2=stderr(e)
    rest: Vec<Vec<u8>>,
}

const LONGS: &[(&[u8], u8, bool)] = &[
    (b"input", b'i', true),
    (b"output", b'o', true),
    (b"error", b'e', true),
    (b"help", 0, false),
    (b"version", 0, false),
];

fn try_help() -> i32 {
    eprintln!("Try '{} --help' for more information.", progname_str());
    EXIT_CANCELED
}

fn optc_to_idx(c: u8) -> usize {
    match c {
        b'i' => 0,
        b'o' => 1,
        b'e' => 2,
        _ => usize::MAX,
    }
}

/// Returns Err(rc) for fatal diagnostics (already printed), or for
/// help/version Err(0) after printing. '+' ordering: stops at the
/// first non-option operand.
fn parse_args(args: &[Vec<u8>]) -> Result<Opts, i32> {
    let mut o = Opts {
        modes: [Mode::default(), Mode::default(), Mode::default()],
        rest: Vec::new(),
    };
    let mut i = 0usize;
    while i < args.len() {
        let a = &args[i];
        if a == b"--" {
            i += 1;
            break;
        }
        if a.len() > 2 && a.starts_with(b"--") {
            let body = &a[2..];
            let (name, eq) = match body.iter().position(|&c| c == b'=') {
                Some(p) => (&body[..p], Some(&body[p + 1..])),
                None => (body, None),
            };
            let mut chosen: Option<&'static (&'static [u8], u8, bool)> = None;
            let mut ambiguous = false;
            for l in LONGS {
                if l.0.starts_with(name) {
                    match chosen {
                        Some(c) if c.0 != l.0 => ambiguous = true,
                        None => chosen = Some(l),
                        _ => {}
                    }
                }
            }
            if ambiguous && !LONGS.iter().any(|l| l.0 == name) {
                let mut poss = String::new();
                for l in LONGS.iter().filter(|l| l.0.starts_with(name)) {
                    poss.push_str(&format!(" '--{}'", String::from_utf8_lossy(l.0)));
                }
                eprintln!(
                    "{}: option '{}' is ambiguous; possibilities:{}",
                    progname_str(),
                    String::from_utf8_lossy(a),
                    poss
                );
                return Err(try_help());
            }
            let Some(&(lname, ch, takes_arg)) = chosen else {
                eprintln!(
                    "{}: unrecognized option '--{}'",
                    progname_str(),
                    String::from_utf8_lossy(name)
                );
                return Err(try_help());
            };
            if ch == 0 {
                if eq.is_some() {
                    eprintln!(
                        "{}: option '--{}' doesn't allow an argument",
                        progname_str(),
                        String::from_utf8_lossy(lname)
                    );
                    return Err(try_help());
                }
                if lname == b"help" {
                    print!("{}", help_text());
                } else {
                    print!("{}", version_text());
                }
                return Err(0);
            }
            let val = if takes_arg {
                match eq {
                    Some(v) => v.to_vec(),
                    None => {
                        i += 1;
                        if i >= args.len() {
                            eprintln!(
                                "{}: option '--{}' requires an argument",
                                progname_str(),
                                String::from_utf8_lossy(lname)
                            );
                            return Err(try_help());
                        }
                        args[i].clone()
                    }
                }
            } else {
                if eq.is_some() {
                    eprintln!(
                        "{}: option '--{}' doesn't allow an argument",
                        progname_str(),
                        String::from_utf8_lossy(lname)
                    );
                    return Err(try_help());
                }
                unreachable!()
            };
            apply_mode_opt(&mut o, ch, val)?;
            i += 1;
            continue;
        }
        if a.len() > 1 && a[0] == b'-' {
            let mut j = 1usize;
            while j < a.len() {
                let c = a[j];
                match c {
                    b'i' | b'o' | b'e' => {
                        let val = if j + 1 < a.len() {
                            a[j + 1..].to_vec()
                        } else {
                            i += 1;
                            if i >= args.len() {
                                eprintln!(
                                    "{}: option requires an argument -- '{}'",
                                    progname_str(),
                                    (c as char).escape_default()
                                );
                                return Err(try_help());
                            }
                            args[i].clone()
                        };
                        apply_mode_opt(&mut o, c, val)?;
                        j = a.len();
                    }
                    _ => {
                        eprintln!(
                            "{}: invalid option -- '{}'",
                            progname_str(),
                            (c as char).escape_default()
                        );
                        return Err(try_help());
                    }
                }
            }
            i += 1;
            continue;
        }
        break;
    }
    o.rest = args[i..].to_vec();
    Ok(o)
}

/// stdbuf[i].optc/optarg/size assignment + 'iL' rejection + parse_size.
/// Returns Ok(false→Err path handled by caller via Err) — actually
/// returns Result<bool,i32>: Ok(true)=continue, Err(rc)=fatal.
fn apply_mode_opt(o: &mut Opts, c: u8, mut optarg: Vec<u8>) -> Result<(), i32> {
    let idx = optc_to_idx(c);
    o.modes[idx].optc = c;
    // while (c_isspace(*optarg)) optarg++;
    let mut k = 0usize;
    while k < optarg.len() && c_isspace(optarg[k]) {
        k += 1;
    }
    optarg = optarg[k..].to_vec();
    o.modes[idx].optarg = Some(optarg.clone());
    if c == b'i' && optarg.first() == Some(&b'L') {
        eprintln!("{}: line buffering stdin is meaningless", progname_str());
        return Err(try_help());
    }
    if optarg.as_slice() != b"L" {
        match parse_size(&optarg) {
            Ok(sz) => o.modes[idx].size = sz,
            Err(e) => {
                if e != 0 {
                    eprintln!(
                        "{}: invalid mode {}: {}",
                        progname_str(),
                        quote(&optarg),
                        err_str(e)
                    );
                } else {
                    eprintln!("{}: invalid mode {}", progname_str(), quote(&optarg));
                }
                return Err(EXIT_CANCELED);
            }
        }
    }
    Ok(())
}

// ---- env setup -----------------------------------------------------

/// putenv("NAME=value") with GNU putenv semantics (no copy, no
/// replacement of an existing entry — appended verbatim).
fn putenv_kv(name: &str, value: &str) -> Result<(), i32> {
    let s = format!("{name}={value}");
    let c = CString::new(s).unwrap();
    let p = c.into_raw();
    if unsafe { putenv(p) } != 0 {
        let e = errno();
        unsafe { drop(CString::from_raw(p)) };
        return Err(e);
    }
    Ok(())
}

/// set_libstdbuf_options: _STDBUF_{I,O,E}=L or =SIZE via putenv.
fn set_libstdbuf_options(o: &Opts) -> bool {
    for m in &o.modes {
        if let Some(arg) = &m.optarg {
            let name = format!("_STDBUF_{}", (m.optc as char).to_ascii_uppercase());
            let val = if arg.first() == Some(&b'L') {
                "L".to_string()
            } else {
                m.size.to_string()
            };
            // GNU putenvs the whole "NAME=value" string; on failure:
            // error(125, errno, "failed to update the environment with %s",
            //       quote(var))
            let whole = format!("{name}={val}");
            match putenv_kv(&name, &val) {
                Ok(()) => {}
                Err(e) => {
                    eprintln!(
                        "{}: failed to update the environment with {}: {}",
                        progname_str(),
                        quote(whole.as_bytes()),
                        err_str(e)
                    );
                    std::process::exit(EXIT_CANCELED);
                }
            }
        }
    }
    o.modes.iter().any(|m| m.optarg.is_some())
}

/// gnulib dir_name: strip trailing slashes, then everything after
/// the last '/'. "/" → "/", "a/b/" → "a", "a" → ".".
fn dir_name(p: &[u8]) -> Vec<u8> {
    let mut e = p.len();
    while e > 1 && p[e - 1] == b'/' {
        e -= 1;
    }
    let mut s = e;
    while s > 0 && p[s - 1] != b'/' {
        s -= 1;
    }
    if s == 0 {
        b".".to_vec()
    } else if s == 1 {
        // leading '/' only
        p[..1].to_vec()
    } else {
        p[..s - 1].to_vec()
    }
}

/// set_program_path: argv0 with '/' → dir_name(argv0); else
/// readlink(/proc/self/exe) → dir_name; else PATH search for an
/// executable named argv0 → dir_name of first hit.
fn set_program_path(arg0: &[u8]) -> Option<Vec<u8>> {
    if arg0.contains(&b'/') {
        return Some(dir_name(arg0));
    }
    // xreadlink("/proc/self/exe")
    let mut buf = vec![0u8; 4096];
    let n = unsafe {
        libc::readlink(
            b"/proc/self/exe\0".as_ptr() as *const libc::c_char,
            buf.as_mut_ptr() as *mut libc::c_char,
            buf.len(),
        )
    };
    if n > 0 {
        return Some(dir_name(&buf[..n as usize]));
    }
    // PATH search fallback
    if let Some(path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&path) {
            let cand = dir.join(std::ffi::OsStr::from_bytes(arg0));
            if unsafe { libc::access(cstr_path(&cand).as_ptr(), libc::X_OK) } == 0 {
                let cb = cand.as_os_str().as_bytes();
                return Some(dir_name(cb));
            }
        }
    }
    None
}

fn cstr_path(p: &std::path::Path) -> CString {
    CString::new(p.as_os_str().as_bytes()).unwrap_or_default()
}

const PKGLIBEXECDIR: &str = "/usr/libexec/sigmaos";
const PKGLIBDIR: &str = "/usr/lib/sigmaos";
const LIB_NAME: &str = "libstdbuf.so";

/// set_LD_PRELOAD: find libstdbuf.so in program_path, then
/// PKGLIBEXECDIR, then bare name; prepend/append to LD_PRELOAD.
fn set_ld_preload(program_path: &[u8]) -> Result<(), i32> {
    let mut candidates: Vec<Vec<u8>> = Vec::new();
    if !program_path.is_empty() {
        let mut c = program_path.to_vec();
        c.push(b'/');
        c.extend_from_slice(LIB_NAME.as_bytes());
        candidates.push(c);
    }
    let mut c = PKGLIBEXECDIR.as_bytes().to_vec();
    c.push(b'/');
    c.extend_from_slice(LIB_NAME.as_bytes());
    candidates.push(c);
    candidates.push(LIB_NAME.as_bytes().to_vec());

    let mut found: Option<Vec<u8>> = None;
    for cand in &candidates {
        let cs = CString::new(cand.clone()).unwrap_or_default();
        let mut sb: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::stat(cs.as_ptr(), &mut sb) } == 0 {
            found = Some(cand.clone());
            break;
        }
    }
    let Some(lib) = found else {
        eprintln!(
            "{}: failed to find {}",
            progname_str(),
            quote(LIB_NAME.as_bytes())
        );
        return Err(EXIT_CANCELED);
    };
    let lib_s = String::from_utf8_lossy(&lib).into_owned();
    let preload = match std::env::var("LD_PRELOAD") {
        Ok(old) if !old.is_empty() => format!("LD_PRELOAD={old}:{lib_s}"),
        _ => format!("LD_PRELOAD={lib_s}"),
    };
    let (name, value) = preload.split_once('=').unwrap();
    match putenv_kv(name, value) {
        Ok(()) => Ok(()),
        Err(e) => {
            eprintln!(
                "{}: failed to update the environment with {}: {}",
                progname_str(),
                quote(preload.as_bytes()),
                err_str(e)
            );
            Err(EXIT_CANCELED)
        }
    }
}

pub fn run() -> i32 {
    let args: Vec<Vec<u8>> = std::env::args_os()
        .skip(1)
        .map(|a| a.as_os_str().as_bytes().to_vec())
        .collect();
    let o = match parse_args(&args) {
        Ok(o) => o,
        Err(rc) => return rc,
    };

    let cmd_args = &o.rest;
    if cmd_args.is_empty() {
        eprintln!("{}: missing operand", progname_str());
        return try_help();
    }
    if !set_libstdbuf_options(&o) {
        eprintln!(
            "{}: you must specify a buffering mode option",
            progname_str()
        );
        return try_help();
    }

    let arg0 = progname();
    let ppath = set_program_path(&arg0).unwrap_or_else(|| PKGLIBDIR.as_bytes().to_vec());
    if let Err(rc) = set_ld_preload(&ppath) {
        return rc;
    }

    // execvp(*argv, argv)
    let prog = String::from_utf8_lossy(&cmd_args[0]).into_owned();
    let mut cmd = std::process::Command::new(&prog);
    cmd.args(cmd_args[1..].iter().map(|a| std::ffi::OsStr::from_bytes(a)));
    let err = cmd.exec();
    let e = err.raw_os_error().unwrap_or(0);
    let status = if e == libc::ENOENT {
        EXIT_ENOENT
    } else {
        EXIT_CANNOT_INVOKE
    };
    eprintln!(
        "{}: failed to run command {}: {}",
        progname_str(),
        quote(&cmd_args[0]),
        err_str(e)
    );
    status
}

fn help_text() -> String {
    let p = progname_str();
    let mut s = String::new();
    s.push_str(&format!("Usage: {p} OPTION... COMMAND\n"));
    s.push_str("Run COMMAND, with modified buffering operations for its standard streams.\n\n");
    s.push_str("Mandatory arguments to long options are mandatory for short options too.\n");
    s.push_str("  -i, --input=MODE   adjust standard input stream buffering\n");
    s.push_str("  -o, --output=MODE  adjust standard output stream buffering\n");
    s.push_str("  -e, --error=MODE   adjust standard error stream buffering\n");
    s.push_str("      --help        display this help and exit\n");
    s.push_str("      --version     output version information and exit\n\n");
    s.push_str("If MODE is 'L' the corresponding stream will be line buffered.\n");
    s.push_str("This option is invalid with standard input.\n\n");
    s.push_str("If MODE is '0' the corresponding stream will be unbuffered.\n\n");
    s.push_str("Otherwise MODE is a number which may be followed by one of the following:\n");
    s.push_str("KB 1000, K 1024, MB 1000*1000, M 1024*1024, and so on for G,T,P,E,Z,Y,R,Q.\n");
    s.push_str("Binary prefixes can be used, too: KiB=K, MiB=M, and so on.\n");
    s.push_str("In this case the corresponding stream will be fully buffered with the buffer\n");
    s.push_str("size set to MODE bytes.\n\n");
    s.push_str("NOTE: If COMMAND adjusts the buffering of its standard streams ('tee' does\n");
    s.push_str("for example) then that will override corresponding changes by 'stdbuf'.\n");
    s.push_str("Also some filters (like 'dd' and 'cat' etc.) don't use streams for I/O,\n");
    s.push_str("and are thus unaffected by 'stdbuf' settings.\n\n");
    s.push_str("Exit status:\n");
    s.push_str("  125  if the stdbuf command itself fails\n");
    s.push_str("  126  if COMMAND is found but cannot be invoked\n");
    s.push_str("  127  if COMMAND cannot be found\n");
    s.push_str("  -    the exit status of COMMAND otherwise\n\n");
    s.push_str("GNU coreutils online help: <https://www.gnu.org/software/coreutils/>\n");
    s.push_str("Full documentation <https://www.gnu.org/software/coreutils/stdbuf>\n");
    s.push_str("or available locally via: info '(coreutils) stdbuf invocation'\n");
    s
}

fn version_text() -> String {
    String::from(
        "stdbuf (SigmaOS) 0.1.0\n\
Copyright (C) 2026 SigmaOS Contributors.\n\
License GPLv3+: GNU GPL version 3 or later <https://www.gnu.org/licenses/gpl.html>.\n\
This is free software: you are free to change and redistribute it.\n\
There is NO WARRANTY, to the extent permitted by law.\n\
\n\
Written by Padraig Brady.\n",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_size_decimal() {
        assert_eq!(parse_size(b"4096"), Ok(4096));
        assert_eq!(parse_size(b"4K"), Ok(4096));
        assert_eq!(parse_size(b"4kB"), Ok(4000));
        assert_eq!(parse_size(b"4KiB"), Ok(4096));
        assert_eq!(parse_size(b"K"), Ok(1024));
        assert_eq!(parse_size(b"0"), Ok(0));
    }

    #[test]
    fn parse_size_invalid() {
        assert!(parse_size(b"xyz").is_err());
        assert!(parse_size(b"-4").is_err());
        assert!(parse_size(b"4 ").is_err());
        assert!(parse_size(b"0x10").is_err());
        assert!(parse_size(b"5X").is_err());
    }

    #[test]
    fn parse_size_overflow_errno() {
        let e = parse_size(b"99999999999999999999999").unwrap_err();
        assert_eq!(e, libc::EOVERFLOW);
        let e2 = parse_size(b"5Q").unwrap_err();
        assert_eq!(e2, libc::EOVERFLOW);
    }

    #[test]
    fn dir_name_cases() {
        assert_eq!(dir_name(b"/usr/bin/stdbuf"), b"/usr/bin".to_vec());
        assert_eq!(dir_name(b"stdbuf"), b".".to_vec());
        assert_eq!(dir_name(b"/stdbuf"), b"/".to_vec());
        assert_eq!(dir_name(b"a/b/"), b"a".to_vec());
        assert_eq!(dir_name(b"a/b"), b"a".to_vec());
    }

    #[test]
    fn options_stop_at_operand() {
        let args = vec![b"cmd".to_vec(), b"-o".to_vec(), b"0".to_vec()];
        let o = parse_args(&args).unwrap();
        assert_eq!(o.rest.len(), 3);
        assert!(o.modes.iter().all(|m| m.optarg.is_none()));
    }

    #[test]
    fn duplicate_option_last_wins() {
        let args = vec![
            b"-i".to_vec(),
            b"0".to_vec(),
            b"-i".to_vec(),
            b"1".to_vec(),
            b"env".to_vec(),
        ];
        let o = parse_args(&args).unwrap();
        assert_eq!(o.modes[0].size, 1);
    }
}
