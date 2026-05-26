# Third-Party Crate Usage by Feature Set

This note tracks the third-party dependency surface for modular builds. The
goal is to keep the minimal VM-capable build small, and to make optional
subsystems pay for their own dependencies.

The current minimal probe command is:

```sh
cargo tree -p cloud-hypervisor \
    --target x86_64-unknown-linux-gnu \
    --no-default-features \
    --features kvm \
    --edges normal
```

## Current Feature Sets

### `kvm`

The `kvm`-only build no longer pulls in the virtio stack. In particular, these
crates are absent unless virtio device features are enabled:

- `block`
- `net_util`
- `rate_limiter`
- `vhost`
- `virtio-bindings`
- `virtio-devices`
- `virtio-queue`
- `vm-virtio`

The remaining third-party-heavy areas are:

- CLI and process setup: `clap`, `env_logger`, `jiff`, `signal-hook`
- Config parsing and serialization: `serde`, `serde_json`, `option_parser`
- Event and tracing infrastructure: `event_monitor`, `flume`, `tracer`
- Platform infrastructure: `acpi_tables`, `pci`, `linux-loader`, `uuid`, `sha2`
- KVM backend: `kvm-bindings`, `kvm-ioctls`

### `kvm,virtio-block,virtio-net,block-raw`

This build adds back the expected virtio block and network dependencies:

- `block`
- `net_util`
- `rate_limiter`
- `virtio-bindings`
- `virtio-devices`
- `virtio-queue`
- `vm-virtio`

This is the intended shape: block, net, and virtio dependencies are attached to
device features, not to the `kvm` platform feature itself.

### Default Features

The default build intentionally pulls in the broad device and management
surface, including:

- `tpm`
- `vfio-ioctls`, `vfio-bindings`, `vfio_user`, `iommufd-*`
- `landlock`
- `seccompiler`
- `micro_http`
- `serial_buffer`
- `vhost`
- block format and compression crates such as `crc-any`, `flate2`, `io-uring`,
  and `zstd`

These are now mostly tied to user-facing feature flags, which is the desired
direction.

## Always-On Dependencies in Minimal Builds

The following dependencies still appear in a `kvm`-only build. They are the
best candidates for the next reduction pass.

| Crate | Current owner | Why it stays in `kvm` | Possible split |
| --- | --- | --- | --- |
| `clap` | `cloud-hypervisor`, `vmm` | Full CLI parsing is always compiled | Add a `cli` or `full-cli` feature, or isolate full option parsing from minimal startup |
| `env_logger` | `cloud-hypervisor` | Logger setup is always compiled | Add a `logging` feature or use a smaller default logger path |
| `jiff` | `cloud-hypervisor` | Logging/time formatting path | Gate with logging or tracing |
| `event_monitor` | `cloud-hypervisor`, `vmm`, `devices` | Event reporting is wired into core crates | Add an `event-monitor` feature with no-op shims |
| `flume` | `event_monitor`, `vmm` | Event channel infrastructure | Falls out if event monitor is optionalized |
| `tracer` | `cloud-hypervisor`, `vmm` | Trace plumbing is always linked even without `tracing` | Make the crate dependency optional and provide no-op helpers |
| `serde_json` | `cloud-hypervisor`, `vmm`, `hypervisor`, `event_monitor`, `tracer`, `vm-lifecycle` | JSON config, API responses, lifecycle/state code | Split config/API JSON from minimal config path; gate event/tracing/lifecycle serialization |
| `acpi_tables` | `vmm`, `devices` | ACPI table generation is still core | Add an `acpi` feature separate from `acpi-hotplug` |
| `pci` | `vmm`, `devices` | Device manager assumes PCI infrastructure | Add a `pci` feature, then decide whether minimal VM still requires PCI transport |
| `linux-loader` | `vmm`, `arch` | Kernel loading support is core | Potentially keep for direct-kernel minimal builds; split PE/ELF/bzImage support later |
| `uuid` | `vmm`, `arch` | Platform/SMBIOS/identity helpers | Gate consumers, or replace random UUID generation in minimal mode |
| `sha2` | `vmm` | Firmware/config measurement helpers | Gate with measured boot, SEV-SNP, IGVM, or related platform features |

## Inverted Tree Findings

These commands identify which local crates keep a dependency alive:

```sh
cargo tree -p cloud-hypervisor --target x86_64-unknown-linux-gnu \
    --no-default-features --features kvm -i serde_json --edges normal

cargo tree -p cloud-hypervisor --target x86_64-unknown-linux-gnu \
    --no-default-features --features kvm -i event_monitor --edges normal

cargo tree -p cloud-hypervisor --target x86_64-unknown-linux-gnu \
    --no-default-features --features kvm -i acpi_tables --edges normal

cargo tree -p cloud-hypervisor --target x86_64-unknown-linux-gnu \
    --no-default-features --features kvm -i pci --edges normal
```

Observed ownership:

- `serde_json` is kept alive by `cloud-hypervisor`, `vmm`, `hypervisor`,
  `event_monitor`, `tracer`, and `vm-lifecycle`.
- `event_monitor` is kept alive by `cloud-hypervisor`, `vmm`, and `devices`.
- `acpi_tables` is kept alive by `vmm` and `devices`.
- `pci` is kept alive by `vmm` and `devices`.
- `clap` is kept alive by both `cloud-hypervisor` and `vmm`.
- `env_logger` is only kept alive by `cloud-hypervisor`.
- `sha2` is only kept alive by `vmm`.

## Recommended Next Passes

1. Make event monitor and tracer dependencies optional.
   This should remove `event_monitor`, `tracer`, `flume`, and part of the
   `serde_json` surface from `kvm`-only builds.

2. Add a logging feature around `env_logger` and `jiff`.
   Minimal builds can still use the `log` facade while avoiding the heavier
   default logger implementation.

3. Split ACPI from ACPI hotplug.
   Today `acpi-hotplug` is optional, but ACPI table generation itself is still
   core. A separate `acpi` feature would make this explicit.

4. Split PCI transport from the core device manager.
   This is larger and riskier, but likely one of the biggest remaining
   reductions if a non-PCI minimal VM path is acceptable.

5. Gate `sha2` behind the platform features that actually need measurements.
   Likely candidates are measured boot, SEV-SNP, IGVM, or firmware-related
   paths.

6. Revisit the top-level binary dependencies.
   Many dependencies are already optional inside `vmm`, but `cloud-hypervisor`
   still depends on CLI, event, tracing, API client, and JSON crates
   unconditionally.
