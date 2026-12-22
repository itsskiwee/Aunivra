# Verified UEFI boot

The optional profile authenticates a chain of images. Firmware must trust the
certificate that signed `EFI/BOOT/BOOTX64.EFI`. The loader checks that
`SecureBoot` is enabled and `SetupMode` is disabled. It then compares the
complete kernel ELF with its embedded SHA-256 digest before parsing it. The
verified kernel checks the initial program and permits only the embedded
program digests for later launches.

The image uses UEFI boot only. The BIOS and development UEFI profiles remain
available for development and do not establish this chain of trust.
The verified kernel also requires CPU NX support and halts before entering
userspace when it is unavailable.

## Build

Supply an existing signing key and certificate. Install `sbsign` and
`sbverify`, or use `osslsigncode` for both operations. Use absolute paths for
the key and certificate.

```powershell
./scripts/build-verified-uefi.ps1 -SigningKey C:/keys/aunivra.key -SigningCertificate C:/keys/aunivra.crt
./scripts/build-verified-uefi.ps1 -SigningKey C:/keys/aunivra.key -SigningCertificate C:/keys/aunivra.crt -SigningBackend osslsigncode
```

The output is `build/aunivra-verified-uefi.img`. The script builds the approved
shell and network tools, embeds their hashes into the kernel, embeds the kernel
hash into the loader, signs and verifies the loader, and packs the image.
`-SignTool` and `-VerifyTool` can select other installations of compatible
tools. The `osslsigncode` verifier needs a certificate chain it can validate.
Keep signing keys outside the repository.

Configure firmware to trust the signing certificate using the platform's
approved Secure Boot enrollment procedure. Test on a machine with a recovery
path before changing its keys. The script does not enroll keys or change
firmware settings. Firmware must actually enforce the signature policy for the
chain to provide authentication. See the
[UEFI Secure Boot specification](https://uefi.org/specs/UEFI/2.9_A/32_Secure_Boot_and_Driver_Signing.html).

## Testing and limitations

```powershell
python scripts/check-verified-boot.py
python scripts/check-secure-boot.py
```

The QEMU check verifies rejection when firmware enforcement is disabled, and
tests approved and modified programs using the development loader. The loader's
digest comparison also has a host unit test. The Secure Boot check creates a
disposable key, signs the loader, enrolls the certificate in a temporary QEMU
firmware store, and checks a successful boot and rejection of an altered kernel,
altered init and unsigned loader.
It requires `openssl`, `osslsigncode`, `virt-fw-vars`, QEMU and Secure Boot
firmware. Use `--help` to select alternative tool and firmware paths. Test keys
are removed when the check exits. Run `python scripts/check-release.py --only
secure-boot` to include its result in a release report. Stable acceptance runs
this check and requires the tools. Test each deployment's actual signing key
and firmware enrollment separately.

The allowlist covers boot-volume programs and is fixed at kernel build time.
Updating an approved program requires rebuilding the kernel and signed loader.
The profile halts when init is missing, altered or exits. Persistent data is not
authenticated or encrypted. Rollback protection, TPM measured boot and
hardware-backed key provisioning remain unimplemented.
