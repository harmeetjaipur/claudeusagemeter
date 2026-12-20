//! Opt-in readings about this computer: processor, graphics, memory and network use.
//! Nothing is measured while the matching setting is off, and nothing here is
//! saved or sent anywhere.

use crate::{gpu, usage::Settings};
use serde::Serialize;
use std::time::{Duration, Instant};
use sysinfo::{MemoryRefreshKind, Networks, System};

/// Processor and graphics use and speeds are averages since the previous sample, so samples
/// taken too close together would be noise.
const MIN_INTERVAL: Duration = Duration::from_millis(900);

/// One switched-on reading, in display order. The values are `None` until
/// there is something to show: all but memory need two samples.
#[derive(Serialize, Clone, PartialEq, Debug)]
#[serde(tag = "key", rename_all = "lowercase")]
pub enum Reading {
    Cpu { pct: Option<f64> },
    Gpu { pct: Option<f64> },
    Memory { used: Option<u64>, total: Option<u64> },
    Network { speed: Option<Speed> },
}

/// Bytes per second.
#[derive(Serialize, Clone, Copy, PartialEq, Debug)]
pub struct Speed {
    pub down: f64,
    pub up: f64,
}

/// Something measured as a change since the last sample.
struct Probe<S, V> {
    source: S,
    sampled_at: Instant,
    value: Option<V>,
}

#[derive(Default)]
pub struct Sampler {
    cpu: Option<Probe<System, f64>>,
    gpu: Option<Probe<gpu::Source, f64>>,
    network: Option<Probe<Networks, Speed>>,
}

impl Sampler {
    /// Measure whatever is switched on, and forget whatever is not.
    pub fn read(&mut self, settings: &Settings) -> Vec<Reading> {
        let mut readings = Vec::new();

        // A probe that cannot be created (an unsupported system, say) leaves
        // its reading empty and is tried again next time.
        if settings.show_cpu {
            if self.cpu.is_none() {
                self.cpu = System::new().ok().map(|mut source| {
                    source.refresh_cpu_usage();
                    Probe { source, sampled_at: Instant::now(), value: None }
                });
            }
            if let Some(probe) = self.cpu.as_mut().filter(|p| p.sampled_at.elapsed() >= MIN_INTERVAL) {
                probe.source.refresh_cpu_usage();
                probe.sampled_at = Instant::now();
                probe.value = Some((probe.source.global_cpu_usage() as f64).clamp(0.0, 100.0));
            }
            readings.push(Reading::Cpu { pct: self.cpu.as_ref().and_then(|p| p.value) });
        } else {
            self.cpu = None;
        }

        if settings.show_gpu && gpu::available() {
            if self.gpu.is_none() {
                self.gpu = gpu::Source::new().map(|source| Probe { source, sampled_at: Instant::now(), value: None });
            }
            if let Some(probe) = self.gpu.as_mut().filter(|p| p.sampled_at.elapsed() >= MIN_INTERVAL) {
                probe.value = probe.source.read();
                probe.sampled_at = Instant::now();
            }
            readings.push(Reading::Gpu { pct: self.gpu.as_ref().and_then(|p| p.value) });
        } else {
            self.gpu = None;
        }

        if settings.show_memory {
            let (used, total) = read_memory().unzip();
            readings.push(Reading::Memory { used, total });
        }

        if settings.show_network {
            if self.network.is_none() {
                self.network = Networks::new_with_refreshed_list()
                    .ok()
                    .map(|source| Probe { source, sampled_at: Instant::now(), value: None });
            }
            if let Some(probe) = self.network.as_mut().filter(|p| p.sampled_at.elapsed() >= MIN_INTERVAL) {
                probe.source.refresh(true);
                let secs = probe.sampled_at.elapsed().as_secs_f64();
                probe.sampled_at = Instant::now();
                let adapters = probe.source.iter().map(|(name, d)| (name.to_string_lossy(), d.received(), d.transmitted()));
                let (down, up) = busiest(adapters);
                probe.value = Some(Speed { down: down as f64 / secs, up: up as f64 / secs });
            }
            readings.push(Reading::Network { speed: self.network.as_ref().and_then(|p| p.value) });
        } else {
            self.network = None;
        }

        readings
    }
}

/// Memory in use and in total, in bytes.
fn read_memory() -> Option<(u64, u64)> {
    let mut source = System::new().ok()?;
    source.refresh_memory_specifics(MemoryRefreshKind::nothing().with_ram());
    Some((source.used_memory(), source.total_memory())).filter(|(_, total)| *total > 0)
}

/// Bytes received and sent by the adapter that moved the most. Traffic through
/// a VPN or virtual machine also passes through the real adapter, so adding
/// adapters together would count it twice.
fn busiest(adapters: impl Iterator<Item = (impl AsRef<str>, u64, u64)>) -> (u64, u64) {
    adapters
        .filter(|(name, _, _)| !is_virtual(name.as_ref()))
        .map(|(_, down, up)| (down, up))
        .max_by_key(|(down, up)| down.saturating_add(*up))
        .unwrap_or((0, 0))
}

/// Loopback and the common virtual machine, container and tunnel adapters.
fn is_virtual(name: &str) -> bool {
    const PREFIXES: &[&str] = &[
        // Windows
        "vethernet", "vswitch", "vmware", "virtualbox", "loopback", "local area connection*",
        // Linux
        "docker", "br-", "veth", "virbr", "vmnet", "vboxnet", "tun", "tap", "wg",
        // macOS
        "utun", "bridge", "awdl", "llw",
    ];
    let name = name.to_lowercase();
    name == "lo" || name == "lo0" || PREFIXES.iter().any(|p| name.starts_with(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_measured_by_default() {
        let mut sampler = Sampler::default();
        assert!(sampler.read(&Settings::default()).is_empty());
        assert!(sampler.cpu.is_none() && sampler.network.is_none());
    }

    #[test]
    fn switching_off_forgets_the_probe() {
        let mut sampler = Sampler::default();
        let on = Settings { show_cpu: true, show_network: true, ..Default::default() };
        // The first sample is only a baseline, so there is no figure yet.
        assert_eq!(sampler.read(&on), [Reading::Cpu { pct: None }, Reading::Network { speed: None }]);
        assert!(sampler.read(&Settings::default()).is_empty());
        assert!(sampler.cpu.is_none() && sampler.network.is_none());
    }

    #[test]
    fn second_sample_has_figures() {
        let mut sampler = Sampler::default();
        let on = Settings { show_cpu: true, show_memory: true, show_network: true, ..Default::default() };
        sampler.read(&on);
        std::thread::sleep(MIN_INTERVAL);
        let readings = sampler.read(&on);
        assert!(matches!(readings[0], Reading::Cpu { pct: Some(p) } if (0.0..=100.0).contains(&p)));
        assert!(matches!(readings[1], Reading::Memory { used: Some(u), total: Some(t) } if u > 0 && u <= t));
        assert!(matches!(readings[2], Reading::Network { speed: Some(s) } if s.down >= 0.0 && s.up >= 0.0));
    }

    #[test]
    fn gpu_sits_between_cpu_and_memory() {
        if !gpu::available() {
            return;
        }
        let mut sampler = Sampler::default();
        let on = Settings { show_cpu: true, show_gpu: true, show_memory: true, ..Default::default() };
        assert_eq!(sampler.read(&on)[1], Reading::Gpu { pct: None });
        std::thread::sleep(MIN_INTERVAL);
        let readings = sampler.read(&on);
        assert!(matches!(readings[0], Reading::Cpu { .. }) && matches!(readings[2], Reading::Memory { .. }));
        // A build machine may have no GPU to report on, but never a wrong figure.
        assert!(matches!(readings[1], Reading::Gpu { pct } if pct.is_none_or(|p| (0.0..=100.0).contains(&p))));
        sampler.read(&Settings::default());
        assert!(sampler.gpu.is_none());
    }

    /// Compare with Task Manager: cargo test gpu_live -- --ignored --nocapture
    #[test]
    #[ignore]
    fn gpu_live() {
        let mut source = gpu::Source::new().expect("GPU counters");
        for _ in 0..5 {
            std::thread::sleep(Duration::from_secs(1));
            let start = Instant::now();
            let pct = source.read();
            println!("{pct:?} in {:?}", start.elapsed());
            assert!(pct.is_some());
        }
    }

    #[test]
    fn traffic_is_not_counted_twice() {
        // A virtual machine downloading: its adapter mirrors the real one.
        let adapters = [("Wi-Fi", 1000, 50), ("vEthernet (WSL)", 60, 1100), ("Ethernet 5", 900, 40), ("lo", 9000, 9000)];
        assert_eq!(busiest(adapters.into_iter()), (1000, 50));
        assert_eq!(busiest([("lo0", 5, 5)].into_iter()), (0, 0));
    }

    #[test]
    fn readings_serialise_with_their_key() {
        let json = serde_json::to_string(&Reading::Cpu { pct: Some(5.0) }).unwrap();
        assert_eq!(json, r#"{"key":"cpu","pct":5.0}"#);
    }
}
