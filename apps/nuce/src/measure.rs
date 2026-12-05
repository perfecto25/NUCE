//! `--measure-startup`: the startup timing contract of the `performance` capability.
//!
//! # Timing basis
//!
//! `first_frame_ms` is "process start to the return of the first present". `/proc/self/stat`
//! `starttime` only has 10 ms resolution, which is far too coarse for a 60 ms budget, so the
//! basis is built from two parts:
//!
//! * `main` takes an [`Instant`] (`CLOCK_MONOTONIC`) as its very first statement. This is the
//!   only cost paid on the normal startup path.
//! * On Linux, the time between `exec` and `main` (kernel image setup, dynamic loading, Rust
//!   runtime init) is estimated by the process CPU time at `main` entry
//!   (`CLOCK_PROCESS_CPUTIME_ID`, nanosecond resolution). That interval is single-threaded and
//!   CPU-bound on a warm page cache, so CPU time equals wall time to well under 1 ms. It is
//!   only read when `--measure-startup` is given. Cold-cache disk waits before `main` are not
//!   counted; the gate measures warm runs.
//!
//! On other OSes the pre-`main` offset is zero (the earliest point in `main`).
//!
//! All values are rounded to whole milliseconds first and `app_ms` is derived from the rounded
//! values, so `app_ms == first_frame_ms - gpu_init_ms` holds exactly in the printed output.

use std::time::{Duration, Instant};

use nuce_render::AdapterKind;

/// Wall-clock origin of the process, as close to exec as is measurable.
#[derive(Debug, Clone, Copy)]
pub struct ProcessStart(Instant);

impl ProcessStart {
    /// Build from the `Instant` taken at the first statement of `main`; adds the estimated
    /// exec-to-main time.
    pub fn from_main_entry(main_entry: Instant) -> Self {
        let pre_main = pre_main_offset().saturating_sub(main_entry.elapsed());
        // `checked_sub` only fails if the monotonic clock is younger than the offset; then use
        // the main-entry time itself.
        Self(main_entry.checked_sub(pre_main).unwrap_or(main_entry))
    }

    /// Time since process start as of `now`.
    pub fn elapsed_at(self, now: Instant) -> Duration {
        now.saturating_duration_since(self.0)
    }
}

#[cfg(target_os = "linux")]
fn pre_main_offset() -> Duration {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `ts` is a valid, writable timespec; the clock id is a constant supported on
    // every Linux kernel.
    let rc = unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &raw mut ts) };
    if rc != 0 {
        return Duration::ZERO;
    }
    Duration::new(
        u64::try_from(ts.tv_sec).unwrap_or(0),
        u32::try_from(ts.tv_nsec).unwrap_or(0),
    )
}

#[cfg(not(target_os = "linux"))]
fn pre_main_offset() -> Duration {
    Duration::ZERO
}

/// The four values printed by `--measure-startup`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Report {
    pub first_frame_ms: u64,
    pub gpu_init_ms: u64,
    pub app_ms: u64,
    pub adapter: AdapterKind,
}

fn round_ms(d: Duration) -> u64 {
    u64::try_from((d.as_micros() + 500) / 1000).unwrap_or(u64::MAX)
}

impl Report {
    pub fn new(first_frame: Duration, gpu_init: Duration, adapter: AdapterKind) -> Self {
        let first_frame_ms = round_ms(first_frame);
        let gpu_init_ms = round_ms(gpu_init).min(first_frame_ms);
        Self {
            first_frame_ms,
            gpu_init_ms,
            app_ms: first_frame_ms - gpu_init_ms,
            adapter,
        }
    }

    /// The exact stdout text.
    pub fn render(&self) -> String {
        let adapter = match self.adapter {
            AdapterKind::Hardware => "hardware",
            AdapterKind::Software => "software",
        };
        format!(
            "first_frame_ms={}\ngpu_init_ms={}\napp_ms={}\nadapter={adapter}\n",
            self.first_frame_ms, self.gpu_init_ms, self.app_ms
        )
    }
}

/// The `counters` build's extra `--measure-startup` lines: what the syntax engine and the asset
/// store did before the first frame (`performance/lazy-syntax-loading-at-startup`). Never part
/// of the normal binary's output.
#[cfg(feature = "counters")]
pub fn counters_report() -> String {
    use nuce_assets::counters::{Category, count};
    use nuce_syntax::counters as syntax;
    format!(
        "syntax_grammar_parses={}\nsyntax_regex_compiles={}\nsyntax_tokenizer_threads={}\n\
         syntax_tokenize_calls={}\nsyntax_language_registries={}\nasset_grammar_lookups={}\n\
         asset_language_configuration_lookups={}\nasset_theme_lookups={}\nasset_index_lookups={}\n",
        syntax::grammar_parses(),
        syntax::regex_compiles(),
        syntax::worker_threads(),
        syntax::tokenize_calls(),
        syntax::language_registries(),
        count(Category::Grammar),
        count(Category::LanguageConfiguration),
        count(Category::Theme),
        count(Category::Index),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    // spec: performance/startup-measurement-mode
    #[test]
    fn app_ms_is_exactly_first_frame_minus_gpu_init() {
        // Both round up (49.6 -> 50, 10.6 -> 11): app_ms must follow the printed values.
        let r = Report::new(
            Duration::from_micros(49_600),
            Duration::from_micros(10_600),
            AdapterKind::Software,
        );
        assert_eq!((r.first_frame_ms, r.gpu_init_ms, r.app_ms), (50, 11, 39));
        assert_eq!(
            r.render(),
            "first_frame_ms=50\ngpu_init_ms=11\napp_ms=39\nadapter=software\n"
        );
    }

    // spec: performance/startup-measurement-mode
    #[test]
    fn gpu_init_never_exceeds_first_frame() {
        let r = Report::new(
            Duration::from_millis(5),
            Duration::from_millis(9),
            AdapterKind::Hardware,
        );
        assert_eq!(r.app_ms, 0);
        assert!(r.render().ends_with("adapter=hardware\n"));
    }
}
