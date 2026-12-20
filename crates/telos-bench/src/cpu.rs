//! Process CPU time, user plus system, so a sample on a loaded machine is not charged
//! for the time the process waited for a core.

use std::time::Duration;

/// CPU time this process has used so far, or `None` where it cannot be read.
#[cfg(unix)]
#[allow(unsafe_code)]
pub(crate) fn used() -> Option<Duration> {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
    // SAFETY: `getrusage` writes a `rusage` through a valid pointer and nothing else.
    let status = unsafe { libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr()) };
    if status != 0 {
        return None;
    }
    // SAFETY: initialized above (zeroed, then filled by a successful `getrusage`).
    let usage = unsafe { usage.assume_init() };
    let time = |t: libc::timeval| {
        Duration::from_secs(u64::try_from(t.tv_sec).unwrap_or(0))
            + Duration::from_micros(u64::try_from(t.tv_usec).unwrap_or(0))
    };
    Some(time(usage.ru_utime) + time(usage.ru_stime))
}

/// CPU time this process has used so far, or `None` where it cannot be read.
#[cfg(not(unix))]
pub(crate) fn used() -> Option<Duration> {
    None
}
