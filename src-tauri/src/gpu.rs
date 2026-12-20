//! How busy the graphics processor is, from counters the system already keeps:
//! the ones behind Task Manager on Windows, and the AMD driver's on Linux.
//! macOS and other Linux drivers offer no such figure without extra tools.

#[cfg(windows)]
pub use windows::{available, Source};

#[cfg(not(windows))]
pub use sysfs::{available, Source};

/// The busiest part of the busiest GPU, as Task Manager shows it. Windows lists
/// use per program and per engine (3D, copy, video and so on): programs sharing
/// an engine add up, while engines run side by side and so do not.
#[cfg(any(windows, test))]
fn busiest_engine(uses: impl Iterator<Item = (String, f64)>) -> f64 {
    let mut engines = std::collections::HashMap::<String, f64>::new();
    for (name, pct) in uses {
        // "pid_123_luid_0x0_0x1_phys_0_eng_0_engtype_3D": all but the program
        // identifies the engine.
        let engine = name.find("luid_").map_or(name.as_str(), |at| &name[at..]);
        *engines.entry(engine.to_string()).or_default() += pct;
    }
    engines.into_values().fold(0.0, f64::max).clamp(0.0, 100.0)
}

#[cfg(windows)]
mod windows {
    use std::ptr::{null, null_mut};
    use windows_sys::core::w;
    use windows_sys::Win32::System::Performance::*;

    pub fn available() -> bool {
        true
    }

    /// An open performance counter query. Figures cover the time between reads.
    pub struct Source {
        query: PDH_HQUERY,
        counter: PDH_HCOUNTER,
    }

    // SAFETY: the handles are not tied to the thread that opened them, and
    // every use goes through `&mut self`.
    unsafe impl Send for Source {}

    impl Source {
        /// Open the counters and take the first, baseline sample.
        pub fn new() -> Option<Self> {
            let mut source = Self { query: null_mut(), counter: null_mut() };
            // SAFETY: the out pointers are valid for each call, and dropping
            // `source` closes the query if a later step fails.
            unsafe {
                if PdhOpenQueryW(null(), 0, &mut source.query) != 0 {
                    return None;
                }
                // The English name works whatever language Windows is in.
                let path = w!(r"\GPU Engine(*)\Utilization Percentage");
                if PdhAddEnglishCounterW(source.query, path, 0, &mut source.counter) != 0 {
                    return None;
                }
                (PdhCollectQueryData(source.query) == 0).then_some(source)
            }
        }

        pub fn read(&mut self) -> Option<f64> {
            let (mut bytes, mut count) = (0u32, 0u32);
            // SAFETY: the first call only asks for the size. The buffer is at
            // least that size and aligned for the items (u64 matches their
            // strictest field), and the names point into it while it is alive.
            unsafe {
                if PdhCollectQueryData(self.query) != 0 {
                    return None;
                }
                let status =
                    PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut bytes, &mut count, null_mut());
                if status != PDH_MORE_DATA {
                    return None;
                }
                let mut buffer = vec![0u64; (bytes as usize).div_ceil(8)];
                let items = buffer.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>();
                if PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut bytes, &mut count, items) != 0 {
                    return None;
                }
                let uses = std::slice::from_raw_parts(items, count as usize)
                    .iter()
                    // A program that has only just started has no figure yet.
                    .filter(|i| matches!(i.FmtValue.CStatus, PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA))
                    .map(|i| (wide_string(i.szName), i.FmtValue.Anonymous.doubleValue));
                Some(super::busiest_engine(uses))
            }
        }
    }

    impl Drop for Source {
        fn drop(&mut self) {
            if !self.query.is_null() {
                // SAFETY: opened in `new` and closed only here.
                unsafe { PdhCloseQuery(self.query) };
            }
        }
    }

    /// SAFETY: `text` must point to a string ending in a zero.
    unsafe fn wide_string(text: *const u16) -> String {
        let len = (0..).take_while(|&i| *text.add(i) != 0).count();
        String::from_utf16_lossy(std::slice::from_raw_parts(text, len))
    }
}

#[cfg(not(windows))]
mod sysfs {
    use std::path::PathBuf;

    /// The AMD driver's "busy" files, one per card. Absent everywhere else.
    fn files() -> Vec<PathBuf> {
        std::fs::read_dir("/sys/class/drm")
            .into_iter()
            .flatten()
            .flatten()
            .map(|card| card.path().join("device/gpu_busy_percent"))
            .filter(|file| file.exists())
            .collect()
    }

    pub fn available() -> bool {
        !files().is_empty()
    }

    pub struct Source(Vec<PathBuf>);

    impl Source {
        pub fn new() -> Option<Self> {
            Some(Self(files())).filter(|s| !s.0.is_empty())
        }

        /// The busiest card.
        pub fn read(&mut self) -> Option<f64> {
            self.0
                .iter()
                .filter_map(|file| std::fs::read_to_string(file).ok()?.trim().parse::<f64>().ok())
                .reduce(f64::max)
                .map(|pct| pct.clamp(0.0, 100.0))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::busiest_engine;

    #[test]
    fn programs_add_up_but_engines_do_not() {
        let uses = [
            ("pid_1_luid_0x0_0xA_phys_0_eng_0_engtype_3D", 30.0),
            ("pid_2_luid_0x0_0xA_phys_0_eng_0_engtype_3D", 15.0),
            ("pid_1_luid_0x0_0xA_phys_0_eng_4_engtype_Copy", 20.0),
            ("pid_1_luid_0x0_0xB_phys_0_eng_0_engtype_3D", 40.0),
        ];
        assert_eq!(busiest_engine(uses.into_iter().map(|(n, p)| (n.to_string(), p))), 45.0);
        assert_eq!(busiest_engine(std::iter::empty()), 0.0);
        let over = [("pid_1_luid_x", 70.0), ("pid_2_luid_x", 70.0)];
        assert_eq!(busiest_engine(over.into_iter().map(|(n, p)| (n.to_string(), p))), 100.0);
    }
}
