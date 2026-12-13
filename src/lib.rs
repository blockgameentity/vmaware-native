mod ffi;
mod technique;

pub use technique::Technique;

use std::sync::{Mutex, PoisonError};

/// Runs one call into VMAware while holding a process-wide lock.
///
/// VMAware is not thread-safe: its result caches and scan state are plain
/// globals with no synchronisation, so two threads scanning at once race on
/// them (on Windows this crashes with an access violation). Every function
/// here is safe to call from any thread, so each FFI call is serialised.
fn vm<T>(call: impl FnOnce() -> T) -> T {
    static LOCK: Mutex<()> = Mutex::new(());
    let _guard = LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    call()
}

/// Aggregated result from a full vmaware scan.
#[derive(Debug, Clone)]
pub struct VmInfo {
    pub brand: Option<String>,
    pub vm_type: Option<String>,
    pub conclusion: String,
    pub is_vm: bool,
    /// Always `false`: upstream `VM::is_hardened()` is deprecated
    /// (scheduled for removal post-2.8.1, "use `detect()` instead")
    /// and is currently stubbed to return `false`.
    #[deprecated(
        since = "0.1.0",
        note = "upstream VMAware deprecated `VM::is_hardened()` (scheduled for removal post-2.8.1, use `detect()` instead) and it always returns false"
    )]
    pub is_hardened: bool,
    pub percentage: u8,
    pub detected_count: u8,
    /// VMAware's total, including reserved enum slots and registered custom techniques.
    pub technique_count: u16,
    pub detected_techniques: Vec<Technique>,
}

/// Returns `true` if a virtual machine is detected using all default techniques.
pub fn detect() -> bool {
    vm(ffi::vm_detect)
}

fn none_if_unknown(value: String) -> Option<String> {
    let value = value.trim().to_owned();

    if value.is_empty() || value.eq_ignore_ascii_case("unknown") {
        None
    } else {
        Some(value)
    }
}

/// Returns the most likely VM brand string (e.g. `"VirtualBox"`, `"VMware"`).
pub fn brand() -> Option<String> {
    none_if_unknown(vm(ffi::vm_brand))
}

/// Returns a human-readable VM type string (e.g. `"Hypervisor (type 2)"`, `"Container"`).
pub fn vm_type() -> Option<String> {
    none_if_unknown(vm(ffi::vm_type_str))
}

/// Returns a 0–100 certainty percentage for VM detection.
pub fn percentage() -> u8 {
    vm(ffi::vm_percentage)
}

/// Returns a plain-English conclusion string (e.g. `"Running inside a VirtualBox"`).
pub fn conclusion() -> String {
    vm(ffi::vm_conclusion)
}

/// Deprecated: upstream `VM::is_hardened()` is deprecated (scheduled for removal
/// post-2.8.1, "use `detect()` instead") and is currently stubbed to always
/// return `false`. This wrapper is kept for compatibility and always returns `false`.
#[deprecated(
    since = "0.1.0",
    note = "upstream VMAware deprecated `VM::is_hardened()` (scheduled for removal post-2.8.1, use `detect()` instead) and it always returns false"
)]
pub fn is_hardened() -> bool {
    vm(ffi::vm_is_hardened)
}

/// Returns how many individual techniques fired a positive result.
pub fn detected_count() -> u8 {
    vm(ffi::vm_detected_count)
}

/// Runs a single technique and returns its result.
///
/// vmaware caches technique results internally, so calling this after [`query`] or
/// [`detect`] is free.
pub fn check(technique: Technique) -> bool {
    vm(|| ffi::vm_check(technique as u8))
}

/// Runs all default techniques and returns the full aggregated result.
///
/// vmaware caches every technique result, so subsequent calls to the individual
/// free functions are inexpensive.
///
/// # Example
/// ```
/// let info = vmaware::query();
/// println!("VM: {} ({}%)", info.is_vm, info.percentage);
/// println!("Brand: {}", info.brand.as_deref().unwrap_or("Unknown"));
/// println!("Type:  {}", info.vm_type.as_deref().unwrap_or("Unknown"));
/// println!("Conclusion: {}", info.conclusion);
/// ```
#[allow(deprecated)]
pub fn query() -> VmInfo {
    let detected_techniques = vm(ffi::vm_detected_techniques)
        .iter()
        .copied()
        .map(|f| {
            Technique::from_u8(f)
                .unwrap_or_else(|| panic!("vmaware returned unknown technique flag {f}"))
        })
        .collect();

    VmInfo {
        brand: brand(),
        vm_type: vm_type(),
        conclusion: conclusion(),
        is_vm: detect(),
        is_hardened: is_hardened(),
        percentage: percentage(),
        detected_count: detected_count(),
        technique_count: vm(ffi::vm_technique_count),
        detected_techniques,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoke_query() {
        let info = query();
        assert!(info.percentage <= 100);
        assert!(info.technique_count > 0);
        // VMAware's total includes reserved enum slots and registered custom techniques.
        assert!(Technique::ALL.len() <= info.technique_count as usize);
        assert!(info.detected_count <= info.technique_count as u8);
        assert_eq!(info.detected_techniques.len(), info.detected_count as usize);
    }

    #[test]
    fn smoke_individual_fns() {
        let pct = percentage();
        assert!(pct <= 100);

        if let Some(brand) = brand() {
            assert!(!brand.is_empty());
            assert_ne!(brand, "Unknown");
        }

        if let Some(vm_type) = vm_type() {
            assert!(!vm_type.is_empty());
            assert_ne!(vm_type, "Unknown");
        }

        assert!(!conclusion().is_empty());
    }

    #[test]
    fn none_if_unknown_filters_placeholders() {
        assert_eq!(none_if_unknown(String::new()), None);
        assert_eq!(none_if_unknown("  \t".into()), None);
        assert_eq!(none_if_unknown("Unknown".into()), None);
        assert_eq!(none_if_unknown(" UNKNOWN \n".into()), None);
        assert_eq!(
            none_if_unknown("  VirtualBox \n".into()),
            Some("VirtualBox".to_owned())
        );
    }

    #[test]
    fn detect_agrees_with_percentage_and_conclusion() {
        // Upstream: detect() is true exactly when the score reaches the threshold,
        // which is also the only case where percentage() reports 100 and the
        // (non-dynamic) conclusion says "Running inside ...".
        let is_vm = detect();
        assert_eq!(is_vm, percentage() == 100);

        let conclusion = conclusion();
        if is_vm {
            assert!(conclusion.starts_with("Running inside"), "{conclusion}");
        } else {
            assert_eq!(conclusion, "Running on bare metal");
        }
    }

    #[test]
    fn no_detections_means_no_vm_evidence() {
        if detected_count() == 0 {
            assert_eq!(percentage(), 0);
            assert_eq!(brand(), None);
            assert_eq!(vm_type(), None);
        }
    }

    #[test]
    fn check_agrees_with_query() {
        // Every technique is enabled by default, so `check` must report exactly
        // the techniques that `query` lists as detected.
        let detected = query().detected_techniques;
        for technique in Technique::ALL.iter().copied() {
            assert_eq!(
                check(technique),
                detected.contains(&technique),
                "{technique:?}"
            );
        }
    }

    #[test]
    #[allow(deprecated)]
    fn is_hardened_is_always_false() {
        assert!(!is_hardened());
        assert!(!query().is_hardened);
    }

    #[test]
    fn technique_name_roundtrip() {
        assert_eq!(Technique::HypervisorBit.name(), "HYPERVISOR_BIT");
        assert_eq!(Technique::Vmid.name(), "VMID");
        assert_eq!(Technique::CpuBrand.name(), "CPU_BRAND");
    }
}
