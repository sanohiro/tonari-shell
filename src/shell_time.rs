use crate::Session;
use std::cell::RefCell;
use std::ffi::CString;

#[cfg(target_env = "musl")]
mod regional;

// Limit padding independently of the literal text supplied by the caller.
// The GNU builtin formats time in a fixed buffer; Tonari also accepts long
// literal formats, but a short prompt cannot request unbounded expansion.
const MAX_TIME_PADDING: usize = 64 * 1024;

struct Directive<'a> {
    flags: &'a str,
    width: &'a str,
    modifier: Option<char>,
    code: Option<char>,
    rest: &'a str,
}

fn directive(after: &str) -> Directive<'_> {
    let width = after.trim_start_matches(['_', '-', '0', '^', '#']);
    let code = width.trim_start_matches(|c: char| c.is_ascii_digit());
    let mut chars = code.chars();
    let first = chars.next();
    let modifier = first.filter(|c| matches!(c, 'E' | 'O'));
    Directive {
        flags: &after[..after.len() - width.len()],
        width: &width[..width.len() - code.len()],
        modifier,
        code: if modifier.is_some() {
            chars.next()
        } else {
            first
        },
        rest: chars.as_str(),
    }
}

fn total_padding(format: &str) -> Option<usize> {
    let mut rest = format;
    let mut total = 0usize;
    while let Some((_, after)) = rest.split_once('%') {
        let token = directive(after);
        if !token.width.is_empty() {
            total = total.checked_add(token.width.parse::<usize>().ok()?)?;
            if total > MAX_TIME_PADDING {
                return None;
            }
        }
        rest = token.rest;
    }
    Some(total)
}

struct Clock {
    #[cfg(target_env = "musl")]
    region: tonari_time_locales::Locale,
    name: Option<String>,
    zone: tz::TimeZone,
    locale_name: String,
    #[cfg(not(target_env = "musl"))]
    locale: libc::locale_t,
}

#[cfg(not(target_env = "musl"))]
impl Drop for Clock {
    fn drop(&mut self) {
        if !self.locale.is_null() {
            unsafe { libc::freelocale(self.locale) };
        }
    }
}

impl Clock {
    fn new(name: Option<String>, locale_name: String) -> Self {
        let zone = match name.as_deref() {
            None => tz::TimeZone::local(),
            Some("") => Ok(tz::TimeZone::utc()),
            Some(name) => tz::TimeZone::from_posix_tz(name).or_else(|error| {
                // Recent slim zoneinfo installations omit some historical US
                // names. Prefer their IANA region, including historical rules.
                let region = match name {
                    "EST5EDT" => "America/New_York",
                    "CST6CDT" => "America/Chicago",
                    "MST7MDT" => "America/Denver",
                    "PST8PDT" => "America/Los_Angeles",
                    _ => return Err(error),
                };
                tz::TimeZone::from_posix_tz(region)
                    .or_else(|_| tz::TimeZone::from_posix_tz(&format!("{name},M3.2.0/2,M11.1.0/2")))
            }),
        }
        .or_else(|error| {
            if let Some(name) = name
                .as_deref()
                .filter(|n| n.len() >= 3 && n.bytes().all(|c| c.is_ascii_alphabetic()))
            {
                tz::TimeZone::from_posix_tz(&format!("{name}0"))
            } else {
                Err(error)
            }
        })
        .unwrap_or_else(|_| tz::TimeZone::utc());
        #[cfg(not(target_env = "musl"))]
        let locale =
            CString::new(locale_name.as_str())
                .ok()
                .map_or(std::ptr::null_mut(), |name| unsafe {
                    libc::newlocale(libc::LC_TIME_MASK, name.as_ptr(), std::ptr::null_mut())
                });
        Self {
            #[cfg(target_env = "musl")]
            region: tonari_time_locales::Locale::find(&locale_name)
                .unwrap_or(tonari_time_locales::POSIX),
            name,
            zone,
            locale_name,
            #[cfg(not(target_env = "musl"))]
            locale,
        }
    }
}

pub(crate) fn format(session: &Session, format: &str, seconds: libc::time_t) -> String {
    try_format(session, format, seconds).unwrap_or_default()
}

pub(crate) fn try_format(session: &Session, format: &str, seconds: i64) -> Option<String> {
    using_clock(session, format, |stamp| stamp(seconds))
}

pub(crate) fn with_formatter<T>(
    session: &Session,
    format: &str,
    run: impl FnOnce(&dyn Fn(i64) -> String) -> T,
) -> T {
    using_clock(session, format, |stamp| {
        run(&|seconds| stamp(seconds).unwrap_or_default())
    })
}

fn using_clock<T>(
    session: &Session,
    format: &str,
    run: impl FnOnce(&dyn Fn(i64) -> Option<String>) -> T,
) -> T {
    let padding = if format.as_bytes().iter().any(u8::is_ascii_digit) {
        let Some(padding) = total_padding(format) else {
            return run(&|_| None);
        };
        padding
    } else {
        0
    };
    let name = session
        .is_exported("TZ")
        .then(|| session.scalar_setting("TZ"))
        .flatten();
    let locale = session.locale_category("LC_TIME").unwrap_or("C".into());
    thread_local! { static CLOCK: RefCell<Option<Clock>> = const { RefCell::new(None) }; }
    CLOCK.with_borrow_mut(|slot| {
        if slot
            .as_ref()
            .is_none_or(|c| c.name.as_deref() != name.as_deref() || c.locale_name != locale)
        {
            *slot = Some(Clock::new(
                name.map(|s| s.into_owned()),
                locale.into_owned(),
            ));
        }
        let clock = slot.as_ref().unwrap();
        run(&|seconds| format_in_zone(clock, format, seconds, padding))
    })
}

fn format_in_zone(clock: &Clock, format: &str, seconds: i64, padding: usize) -> Option<String> {
    let calendar = |secs: i64| {
        let local = clock.zone.find_local_time_type(secs).ok()?;
        let shifted = secs.checked_add(i64::from(local.ut_offset()))?;
        let mut tm = std::mem::MaybeUninit::uninit();
        if unsafe { libc::gmtime_r(&shifted, tm.as_mut_ptr()) }.is_null() {
            return None;
        }
        Some((secs, local, unsafe { tm.assume_init() }))
    };
    let (seconds, local, mut tm) = calendar(seconds).or_else(|| calendar(0))?;
    let offset = local.ut_offset();
    tm.tm_isdst = i32::from(local.is_dst());
    tm.tm_gmtoff = offset.into();

    let designation = local.time_zone_designation();
    let designation = if designation.is_empty() {
        "UTC"
    } else {
        designation
    };
    if let Some(text) = numeric_time(format, seconds, &tm, designation, offset) {
        return Some(text);
    }
    #[cfg(target_env = "musl")]
    let localized;
    #[cfg(target_env = "musl")]
    let format = {
        localized = regional::expand(clock.region, format, &tm, &|spec| {
            format_in_zone(clock, spec, seconds, padding)
        });
        if !localized.contains('%') {
            return Some(localized);
        }
        if let Some(text) = numeric_time(&localized, seconds, &tm, designation, offset) {
            return Some(text);
        }
        localized.as_str()
    };
    let zone_name = CString::new(designation).ok()?;
    tm.tm_zone = zone_name.as_ptr().cast_mut();

    // strftime's %s can consult the process zone; musl also verifies its own
    // zone pointers for %Z. Render those directives from the shell's zone.
    let mut fmt = String::with_capacity(format.len() + 2);
    fmt.push(' ');
    let mut rest = format;
    while let Some((prefix, after)) = rest.split_once('%') {
        fmt.push_str(prefix);
        let token = directive(after);
        let source = &after[..after.len() - token.rest.len()];
        rest = token.rest;
        let mut value = match token.code {
            Some('s') => seconds.to_string(),
            Some('Z') => {
                let mut name = designation.to_owned();
                if token.flags.contains('#') {
                    name.make_ascii_lowercase();
                } else if token.flags.contains('^') {
                    name.make_ascii_uppercase();
                }
                name
            }
            Some('z') if token.modifier.is_none() || !cfg!(target_env = "gnu") => {
                let mut value = String::new();
                push_zone_offset(&mut value, offset);
                let flag = token
                    .flags
                    .bytes()
                    .rev()
                    .find(|b| matches!(b, b'0' | b'-' | b'_'));
                let width: usize = if token.width.is_empty() {
                    0
                } else {
                    token.width.parse().ok()?
                };
                let (sign, digits) = value.split_at(1);
                let pad = width.saturating_sub(value.len());
                match flag {
                    Some(b'-') | Some(b'_') if flag == Some(b'-') || token.width.is_empty() => {
                        fmt.push_str(sign);
                        let significant = digits.trim_start_matches('0');
                        let significant = if significant.is_empty() {
                            "0"
                        } else {
                            significant
                        };
                        if flag == Some(b'_') {
                            fmt.extend(std::iter::repeat_n(' ', digits.len() - significant.len()));
                        }
                        fmt.push_str(significant);
                    }
                    Some(b'0') => {
                        fmt.push_str(sign);
                        fmt.extend(std::iter::repeat_n('0', pad));
                        fmt.push_str(digits);
                    }
                    _ => {
                        fmt.extend(std::iter::repeat_n(' ', pad));
                        fmt.push_str(&value);
                    }
                }
                continue;
            }
            Some('%') if token.modifier.is_none() => "%".to_owned(),
            _ => {
                fmt.push('%');
                fmt.push_str(source);
                continue;
            }
        };
        if !token.width.is_empty() {
            let size = token.width.parse::<usize>().ok()?;
            let pad = token
                .flags
                .bytes()
                .rev()
                .find(|c| matches!(c, b'0' | b'-' | b'_'));
            fmt.extend(std::iter::repeat_n(
                if pad == Some(b'0') { '0' } else { ' ' },
                size.saturating_sub(value.len()),
            ));
        }
        if value.contains('%') {
            value = value.replace('%', "%%");
        }
        fmt.push_str(&value);
    }
    fmt.push_str(rest);
    // A literal prefix distinguishes an empty conversion from a short buffer.
    let mut size = (fmt.len() + 1).max(128);
    let fmt = std::ffi::CString::new(fmt).ok()?;
    // Some libc implementations also return zero on an invalid directive.
    // Bound retries by the input, so a rejected format cannot
    // keep doubling the buffer. Arbitrarily long ordinary formats still fit.
    let max = fmt
        .as_bytes()
        .len()
        .saturating_mul(256)
        .saturating_add(padding)
        .max(size);
    loop {
        let mut bytes = Vec::<u8>::new();
        bytes.try_reserve_exact(size).ok()?;
        let n = unsafe {
            #[cfg(target_env = "musl")]
            {
                libc::strftime(bytes.as_mut_ptr().cast(), size, fmt.as_ptr(), &tm)
            }
            #[cfg(not(target_env = "musl"))]
            if clock.locale.is_null() {
                libc::strftime(bytes.as_mut_ptr().cast(), size, fmt.as_ptr(), &tm)
            } else {
                libc::strftime_l(
                    bytes.as_mut_ptr().cast(),
                    size,
                    fmt.as_ptr(),
                    &tm,
                    clock.locale,
                )
            }
        };
        if n > 0 {
            unsafe { bytes.set_len(n) };
            bytes.copy_within(1.., 0);
            bytes.pop();
            return Some(
                String::from_utf8(bytes)
                    .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()),
            );
        }
        if size >= max {
            return None;
        }
        size = size.saturating_mul(2).min(max);
    }
}

fn pair(dst: &mut String, n: i32) {
    dst.push(char::from(b'0' + (n / 10) as u8));
    dst.push(char::from(b'0' + (n % 10) as u8));
}

fn push_zone_offset(out: &mut String, offset: i32) {
    let minutes = (offset / 60).unsigned_abs();
    out.push(if offset < 0 { '-' } else { '+' });
    let hours = minutes / 60;
    if hours < 100 {
        pair(out, hours as i32);
    } else {
        use std::fmt::Write;
        write!(out, "{hours}").unwrap();
    }
    pair(out, (minutes % 60) as i32);
}

// Numeric log timestamps have no locale text or alternate digits. Render them
// directly without passing each numeric component through libc's formatter.
fn numeric_time(
    format: &str,
    seconds: i64,
    tm: &libc::tm,
    zone: &str,
    offset: i32,
) -> Option<String> {
    use std::fmt::Write;
    let year = tm.tm_year.checked_add(1900)?;
    if !(1000..=9999).contains(&year) {
        return None;
    }
    if let Some((_, after)) = format.split_once('%')
        && !matches!(
            after.as_bytes().first(),
            Some(
                b'Y' | b'F'
                    | b'm'
                    | b'd'
                    | b'H'
                    | b'M'
                    | b'S'
                    | b'T'
                    | b'R'
                    | b's'
                    | b'z'
                    | b'Z'
                    | b'%'
            )
        )
    {
        return None;
    }
    let mut result = String::with_capacity(format.len() + 16);
    let mut rest = format;
    while let Some((text, after)) = rest.split_once('%') {
        result.push_str(text);
        let (&byte, _) = after.as_bytes().split_first()?;
        match byte {
            b'Y' | b'F' => {
                pair(&mut result, year / 100);
                pair(&mut result, year % 100);
                if byte == b'F' {
                    result.push('-');
                    pair(&mut result, tm.tm_mon + 1);
                    result.push('-');
                    pair(&mut result, tm.tm_mday);
                }
            }
            b'm' => pair(&mut result, tm.tm_mon + 1),
            b'd' => pair(&mut result, tm.tm_mday),
            b'H' => pair(&mut result, tm.tm_hour),
            b'M' => pair(&mut result, tm.tm_min),
            b'S' => pair(&mut result, tm.tm_sec),
            b'T' | b'R' => {
                pair(&mut result, tm.tm_hour);
                result.push(':');
                pair(&mut result, tm.tm_min);
                if byte == b'T' {
                    result.push(':');
                    pair(&mut result, tm.tm_sec);
                }
            }
            b's' => write!(result, "{seconds}").ok()?,
            b'z' => push_zone_offset(&mut result, offset),
            b'Z' => result.push_str(zone),
            b'%' => result.push('%'),
            _ => return None,
        }
        rest = &after[1..];
    }
    result.push_str(rest);
    Some(result)
}
