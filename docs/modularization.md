# Modularization Notes

This document tracks the current modularization work on the `modular_components`
branch and the remaining areas that can be split into smaller build-time
features.

## Modularized So Far

The `virtio-devices` crate now has default-on feature gates for these device
families:

- `balloon`
- `block`
- `console`
- `iommu`
- `mem`
- `net`
- `pmem`
- `rng`
- `vdpa`
- `vhost-user`
- `vsock`
- `watchdog`

Some `virtio-devices` dependencies are optional and only enabled by the relevant
device features:

- `block` is enabled by block and vhost-user support.
- `net_util` is enabled by net and vhost-user support.
- `vhost` is enabled by vDPA and vhost-user support.

The `vmm` crate exposes matching top-level feature aliases:

- `virtio-balloon`
- `virtio-block`
- `virtio-console`
- `virtio-iommu`
- `virtio-mem`
- `virtio-net`
- `virtio-pmem`
- `virtio-rng`
- `virtio-vdpa`
- `virtio-vhost-user`
- `virtio-vsock`
- `virtio-watchdog`
- `virtio-default-devices`

The `cloud-hypervisor` crate forwards the same `virtio-*` feature names to
`vmm`. The default build still enables the normal full device set through
`virtio-default-devices`.

The VMM device creation paths are partially feature-gated. A minimal KVM build
with only block and net now compiles:

```bash
cargo build -p cloud-hypervisor --no-default-features --features kvm,virtio-block,virtio-net,block-raw
```

`--no-default-features` by itself is intentionally not a complete executable
configuration: at least one hypervisor backend and the required device/storage
features must be selected.

When a disabled virtio device is requested through a still-visible runtime path,
the VMM returns `VirtioFeatureDisabled(...)` instead of relying on the device
implementation being compiled in.

The block crate now has default-on image-format features:

- `raw`
- `qcow2`
- `vhd`
- `vhdx`

These are forwarded through `vmm` and `cloud-hypervisor` as:

- `block-raw`
- `block-qcow2`
- `block-vhd`
- `block-vhdx`
- `block-default-formats`

This allows a virtio-block build to keep only the disk image formats needed by a
specific deployment. For example, a block/net KVM build with only raw disk image
support can be built with:

```bash
cargo build -p cloud-hypervisor --no-default-features --features kvm,virtio-block,virtio-net,block-raw
```

TPM support is now optional through the `tpm` feature. The feature is enabled by
default to preserve the standard build, and is forwarded from `cloud-hypervisor`
to `vmm` and `devices`. Builds without `tpm` do not compile the `devices::tpm`
module or the `tpm` crate.

Landlock support is now optional through the `landlock` feature. The feature is
enabled by default and forwarded from `cloud-hypervisor` to `vmm`. Builds
without `landlock` hide the `--landlock` and `--landlock-rules` CLI options and
do not compile the Landlock crate or rule application paths.

The HTTP API server is now optional through the `http_api` feature. The feature
is enabled by default and forwarded from `cloud-hypervisor` to `vmm`. Builds
without `http_api` hide `--api-socket`, do not compile `micro_http`, and omit
HTTP API thread startup/shutdown.

The D-Bus API server is optional through the existing `dbus_api` feature. The
feature is disabled by default. Builds without `dbus_api` hide the D-Bus CLI
options, do not compile `zbus`, and omit D-Bus API thread startup/shutdown.

VFIO passthrough support is now optional through the `vfio`, `vfio-kvm`, and
`vfio-mshv` features. The KVM default build enables `vfio-kvm` to preserve the
standard feature set. Builds without VFIO do not compile the `vfio-ioctls`,
`vfio-bindings`, or `iommufd-ioctls` dependency paths and reject VFIO device
configuration with `ComponentFeatureDisabled("vfio")`.

VFIO-user support is now optional through the `vfio-user` feature. The feature
is enabled by default to preserve the standard build. Builds without
`vfio-user` hide the `--user-device` CLI option, do not compile the
`vfio_user` dependency, and reject VFIO-user device configuration with
`ComponentFeatureDisabled("vfio-user")`.

Seccomp support is now optional through the `seccomp` feature. The feature is
enabled by default and forwarded from `cloud-hypervisor` to `vmm` and
`virtio-devices`. Builds without `seccomp` hide the `--seccomp` CLI option, use
no-op seccomp filter plumbing, and do not compile the `seccompiler` crate.

NUMA configuration support is now optional through the `numa` feature. The
feature is enabled by default and forwarded from `cloud-hypervisor` to `vmm`.
Builds without `numa` hide the `--numa` CLI option, skip NUMA command-line
parsing, and reject NUMA configuration during validation.

The `fw_cfg`, `pvmemcontrol`, and `ivshmem` components are optional through
their existing feature gates. The `cloud-hypervisor` crate forwards each feature
to `vmm`, and `vmm` forwards the device-specific pieces to `devices` where
needed. Builds without these features hide their CLI options and avoid compiling
their device modules.

Serial, console, and debug-console support is now optional through the
`console-devices` feature. The feature is enabled by default and forwarded from
`cloud-hypervisor` to `vmm`. Builds without `console-devices` hide `--serial`,
`--console`, and `--debug-console`, skip serial/debug-console device creation,
and do not compile the `serial_buffer` crate or `devices::debug_console` module.

ACPI hotplug configuration is now optional through the `acpi-hotplug` feature.
The feature is enabled by default and forwarded from `cloud-hypervisor` to
`vmm`. Builds without `acpi-hotplug` reject CPU hotplug and ACPI memory hotplug
configuration during validation.

Migration control APIs are now optional through the `migration` feature. The
feature is enabled by default and forwarded from `cloud-hypervisor` to `vmm`.
Builds without `migration` hide the `ch-remote send-migration` and
`ch-remote receive-migration` commands, omit the matching HTTP routes, and make
the D-Bus methods return an explicit feature-disabled error. The VMM live
migration API actions, request-handler methods, migration transport module, and
receive/send state-machine helpers are also omitted when the feature is
disabled.

Snapshot and restore control APIs are now optional through the
`snapshot-restore` feature. The feature is enabled by default and forwarded from
`cloud-hypervisor` to `vmm`. Builds without `snapshot-restore` hide
`cloud-hypervisor --restore`, hide the `ch-remote snapshot` and
`ch-remote restore` commands, omit the matching HTTP routes, and make the D-Bus
methods return an explicit feature-disabled error. The VMM snapshot/restore API
actions, request-handler methods, restore configuration entry points, and VM
restore helper path are also omitted when the feature is disabled.

Architecture and platform support is controlled by explicit feature gates:

- `kvm`
- `mshv`
- `tdx`
- `sev_snp`
- `igvm`

KVM remains enabled in the default build. MSHV is optional and only compiled
when the `mshv` feature is selected. TDX is KVM-backed, so enabling `tdx` also
enables `kvm` through the feature graph. SEV-SNP and IGVM are split from the
hypervisor backend choice so builds can combine them with the backend they need,
for example `kvm,sev_snp` or `mshv,sev_snp`. IGVM parsing/loading is optional
through `igvm`; SEV-SNP enables the IGVM crates it needs for SNP policy and VMSA
types without forcing MSHV.

## Further Modularization Candidates

The CLI surface can be feature-gated so options for disabled devices are hidden,
for example `--balloon`, `--rng`, `--pmem`, `--vdpa`, `--vsock`, `--fs`, and
related options.

The API and hotplug surface can be feature-gated so requests for disabled device
families are removed or rejected earlier. The OpenAPI document should be updated
alongside that work.

Configuration structs, fields, and parsers can be further gated. Types such as
`DiskConfig`, `NetConfig`, `PmemConfig`, `VsockConfig`, `VdpaConfig`, and related
parsers still exist mostly unconditionally.

Disk image type help text and config validation can be refined further so
disabled block image formats are not advertised in `image_type=<...>` syntax.

Minimal builds currently compile but can produce warning noise from unused
imports, variables, constants, and helper functions when device features are
disabled. These warnings should be cleaned up.

The virtio infrastructure now has an explicit `virtio` feature. A `kvm`-only
build no longer pulls the `block`, `net_util`, `rate_limiter`, `vhost`,
`virtio-bindings`, `virtio-devices`, or `vm-virtio` crates through the VMM
dependency graph. Device features such as `virtio-block`, `virtio-net`, and
`virtio-vhost-user` opt back into the shared virtio layer and their
device-specific dependencies.

Event monitoring and tracing are optional dependency groups. A `kvm`-only build
no longer pulls `event_monitor`, `flume`, or `tracer`; those return through the
`event-monitor`, `dbus_api`, or `tracing` features as needed.

The remote CLI is optional behind the `remote` feature. Minimal VMM builds no
longer pull `api_client`, `env_logger`, or the top-level `serde_json`
dependency used by `ch-remote`. The `ch-remote` binary declares
`required-features = ["remote"]`.

SEV measured boot hashing dependencies are tied to `sev_snp`. A `kvm`-only
build no longer pulls `sha2`.

Dependency-level shrinking remains useful for the non-virtio VMM core. Even a
`kvm`-only build still includes broad VMM infrastructure such as PCI, ACPI
table generation, CLI parsing, and configuration machinery because those areas
are not yet independently gated.

The migration-related dependency split now separates the trait layer from the
live migration protocol. The core lifecycle and state traits such as `Pausable`,
`Snapshottable`, `Transportable`, `Snapshot`, `MemoryRangeTable`, and
`MigratableError` now live in the lighter `vm-lifecycle` crate. Devices, PCI,
virtio devices, and core VMM paths use `vm-lifecycle` directly. The heavier
`vm-migration` crate now contains the live migration protocol and migration
progress context, depends on `vm-lifecycle`, and is optional in `vmm`; minimal
builds without the `migration` feature no longer compile `vm-migration`.
