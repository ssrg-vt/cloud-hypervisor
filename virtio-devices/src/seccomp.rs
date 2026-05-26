#[cfg(feature = "seccomp")]
pub use seccompiler::{BpfProgram, Error, SeccompAction, apply_filter};

#[cfg(feature = "seccomp")]
pub use crate::seccomp_filters::{Thread, get_seccomp_filter};

#[cfg(not(feature = "seccomp"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeccompAction {
    Allow,
    Log,
    Trap,
}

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
#[derive(Clone, Copy)]
pub enum Thread {
    VirtioBalloon,
    VirtioBlock,
    VirtioConsole,
    VirtioIommu,
    VirtioMem,
    VirtioNet,
    VirtioNetCtl,
    VirtioPmem,
    VirtioRng,
    VirtioVhostBlock,
    VirtioVhostFs,
    VirtioGenericVhostUser,
    VirtioVhostNet,
    VirtioVhostNetCtl,
    VirtioVsock,
    VirtioWatchdog,
}

#[cfg(not(feature = "seccomp"))]
pub fn get_seccomp_filter(
    _seccomp_action: &SeccompAction,
    _thread_type: Thread,
) -> Result<BpfProgram, Error> {
    Ok(vec![])
}

#[cfg(not(feature = "seccomp"))]
pub fn apply_filter(_filter: &[()]) -> Result<(), Error> {
    Ok(())
}
