#[cfg(feature = "seccomp")]
pub use seccompiler::{BpfProgram, BpfProgramRef, Error, apply_filter};

#[cfg(feature = "seccomp")]
pub use seccompiler::SeccompAction;

#[cfg(all(not(feature = "seccomp"), feature = "virtio"))]
pub use virtio_devices::seccomp::SeccompAction;

#[cfg(all(not(feature = "seccomp"), not(feature = "virtio")))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeccompAction {
    Allow,
    Log,
    Trap,
}

#[cfg(feature = "seccomp")]
pub use crate::seccomp_filters::{Thread, get_seccomp_filter};

#[cfg(not(feature = "seccomp"))]
#[derive(Debug)]
pub struct Error;

#[cfg(not(feature = "seccomp"))]
impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("seccomp support is disabled")
    }
}

#[cfg(not(feature = "seccomp"))]
impl std::error::Error for Error {}

#[cfg(not(feature = "seccomp"))]
pub type BpfProgram = Vec<()>;

#[cfg(not(feature = "seccomp"))]
pub type BpfProgramRef<'a> = &'a [()];

#[cfg(not(feature = "seccomp"))]
#[derive(Clone, Copy)]
pub enum Thread {
    Vmm,
    Vcpu,
    HttpApi,
    SignalHandler,
    PtyForeground,
    SerialManager,
    EventMonitor,
    #[cfg(feature = "dbus_api")]
    DBusApi,
}

#[cfg(not(feature = "seccomp"))]
pub fn get_seccomp_filter(
    _seccomp_action: &SeccompAction,
    _thread_type: Thread,
    _hypervisor_type: Option<hypervisor::HypervisorType>,
) -> Result<BpfProgram, Error> {
    Ok(vec![])
}

#[cfg(not(feature = "seccomp"))]
pub fn apply_filter(_filter: BpfProgramRef<'_>) -> Result<(), Error> {
    Ok(())
}
