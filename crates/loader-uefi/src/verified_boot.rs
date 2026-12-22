//! The signed UEFI image binds the complete kernel ELF to a build-time digest.
//! Firmware must authenticate the loader through its enrolled Secure Boot keys.
use uefi::{cstr16, runtime::{get_variable, VariableVendor}};

pub fn firmware_enforcing() -> bool {
    let mut secure = [0u8; 1];
    let mut setup = [0u8; 1];
    let vendor = &VariableVendor::GLOBAL_VARIABLE;
    let secure_ok = get_variable(cstr16!("SecureBoot"), vendor, &mut secure)
        .is_ok_and(|(value, _)| value == [1]);
    let setup_ok = get_variable(cstr16!("SetupMode"), vendor, &mut setup)
        .is_ok_and(|(value, _)| value == [0]);
    secure_ok && setup_ok
}

pub fn kernel_matches(kernel: &[u8]) -> bool {
    aunivra_loader_uefi::integrity::kernel_matches(kernel)
}
