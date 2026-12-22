//! CPU identification and feature reporting from architectural CPUID leaves.

#[cfg(target_arch = "x86")]
use core::arch::x86::{__cpuid, __cpuid_count, CpuidResult};
#[cfg(target_arch = "x86_64")]
use core::arch::x86_64::{__cpuid, __cpuid_count, CpuidResult};
use core::fmt::Write;

fn leaf(maximum: u32, number: u32, subleaf: u32) -> Option<CpuidResult> {
    (number <= maximum).then(|| __cpuid_count(number, subleaf))
}

/// Report raw feature words as well as commonly used features. Feature bits
/// describe hardware support; OS-managed state may still be disabled.
pub fn report() {
    let basic = __cpuid(0);
    let extended = __cpuid(0x8000_0000).eax;
    let mut vendor = [0u8; 12];
    vendor[..4].copy_from_slice(&basic.ebx.to_le_bytes());
    vendor[4..8].copy_from_slice(&basic.edx.to_le_bytes());
    vendor[8..].copy_from_slice(&basic.ecx.to_le_bytes());
    let vendor = core::str::from_utf8(&vendor).unwrap_or("unknown");
    let mut output = crate::SerialWriter;
    let _ = writeln!(output, "AUNIVRA: CPU vendor={} max_basic={:x} max_extended={:x}", vendor, basic.eax, extended);

    if extended >= 0x8000_0004 {
        let mut brand = [0u8; 48];
        for index in 0..3 {
            let r = __cpuid(0x8000_0002 + index as u32);
            for (word, bytes) in [r.eax, r.ebx, r.ecx, r.edx]
                .iter().zip(brand[index * 16..index * 16 + 16].chunks_exact_mut(4))
            {
                bytes.copy_from_slice(&word.to_le_bytes());
            }
        }
        let name = core::str::from_utf8(&brand).unwrap_or("unknown")
            .trim_matches(|c: char| c == '\0' || c.is_ascii_whitespace());
        let _ = writeln!(output, "AUNIVRA: CPU brand={}", name);
    }
    let one = leaf(basic.eax, 1, 0);
    if let Some(r) = one {
        let base_family = (r.eax >> 8) & 0xf;
        let base_model = (r.eax >> 4) & 0xf;
        let family = base_family + if base_family == 0xf { (r.eax >> 20) & 0xff } else { 0 };
        let model = base_model | if base_family == 6 || base_family == 0xf { (r.eax >> 12) & 0xf0 } else { 0 };
        let _ = writeln!(output, "AUNIVRA: CPU family={} model={} stepping={} logical_per_package={} ecx={:08x} edx={:08x}",
            family, model, r.eax & 0xf, (r.ebx >> 16) & 0xff, r.ecx, r.edx);
        for (name, present) in [
            ("fpu", r.edx & (1 << 0) != 0), ("tsc", r.edx & (1 << 4) != 0),
            ("msr", r.edx & (1 << 5) != 0), ("apic", r.edx & (1 << 9) != 0),
            ("sse", r.edx & (1 << 25) != 0), ("sse2", r.edx & (1 << 26) != 0),
            ("sse3", r.ecx & (1 << 0) != 0), ("ssse3", r.ecx & (1 << 9) != 0),
            ("sse4.1", r.ecx & (1 << 19) != 0), ("sse4.2", r.ecx & (1 << 20) != 0),
            ("aes", r.ecx & (1 << 25) != 0), ("xsave", r.ecx & (1 << 26) != 0),
            ("avx", r.ecx & (1 << 28) != 0), ("rdrand", r.ecx & (1 << 30) != 0),
            ("x2apic", r.ecx & (1 << 21) != 0),
        ] {
            if present { let _ = write!(output, " {}", name); }
        }
        let _ = writeln!(output);
    }
    if let Some(r) = leaf(basic.eax, 7, 0) {
        let _ = writeln!(output, "AUNIVRA: CPU leaf7 ebx={:08x} ecx={:08x} edx={:08x}", r.ebx, r.ecx, r.edx);
    }
    if extended >= 0x8000_0001 {
        let r = __cpuid(0x8000_0001);
        let invariant = extended >= 0x8000_0007 && __cpuid(0x8000_0007).edx & (1 << 8) != 0;
        let widths = if extended >= 0x8000_0008 { __cpuid(0x8000_0008).eax } else { 0 };
        let _ = writeln!(output, "AUNIVRA: CPU extended ecx={:08x} edx={:08x} nx={} page1g={} invariant_tsc={} physical_bits={} virtual_bits={}",
            r.ecx, r.edx, (r.edx >> 20) & 1, (r.edx >> 26) & 1, u8::from(invariant), widths & 0xff, (widths >> 8) & 0xff);
    }
    if let Some(r) = leaf(basic.eax, 0x15, 0) {
        let _ = writeln!(output, "AUNIVRA: CPU tsc_ratio_den={} numerator={} crystal_hz={}", r.eax, r.ebx, r.ecx);
    }
}
