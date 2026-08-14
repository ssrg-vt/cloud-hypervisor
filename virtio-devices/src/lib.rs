// Copyright 2018 Amazon.com, Inc. or its affiliates. All Rights Reserved.
//
// Portions Copyright 2017 The Chromium OS Authors. All rights reserved.
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE-BSD-3-Clause file.
//
// Copyright © 2019 Intel Corporation
//
// SPDX-License-Identifier: Apache-2.0 AND BSD-3-Clause

//! Implements virtio devices, queues, and transport mechanisms.

use std::io;
use std::sync::atomic::{AtomicU8, Ordering};

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[macro_use]
mod device;
#[cfg(feature = "balloon")]
pub mod balloon;
#[cfg(feature = "block")]
pub mod block;
#[cfg(feature = "console")]
mod console;
pub mod epoll_helper;
#[cfg(feature = "iommu")]
mod iommu;
#[cfg(feature = "mem")]
pub mod mem;
#[cfg(feature = "net")]
pub mod net;
#[cfg(feature = "pmem")]
mod pmem;
#[cfg(feature = "rng")]
mod rng;
pub mod seccomp;
#[cfg(feature = "seccomp")]
pub mod seccomp_filters;
mod thread_helper;
pub mod transport;
#[cfg(feature = "vdpa")]
pub mod vdpa;
#[cfg(feature = "vhost-user")]
pub mod vhost_user;
#[cfg(feature = "vsock")]
pub mod vsock;
#[cfg(feature = "watchdog")]
pub mod watchdog;

use vm_memory::bitmap::AtomicBitmap;
use vm_memory::{GuestAddress, GuestMemory};
use vm_virtio::VirtioDeviceType;

#[cfg(feature = "mprotect")]
use libc::{PROT_READ, PROT_WRITE, c_int, c_void, size_t};

#[cfg(feature = "mprotect")]
const PKEY_ALL_ACCESS: size_t = 0;
#[cfg(feature = "mprotect")]
const PKEY_DISABLE_ACCESS: size_t = 1;

#[cfg(feature = "balloon")]
pub use self::balloon::Balloon;
#[cfg(feature = "block")]
pub use self::block::{Block, BlockState};
#[cfg(feature = "console")]
pub use self::console::{Console, ConsoleResizer, Endpoint};
pub use self::device::{
    ActivationContext, DmaRemapping, VirtioCommon, VirtioDevice, VirtioInterrupt,
    VirtioInterruptType, VirtioSharedMemoryList,
};
pub use self::epoll_helper::{
    EPOLL_HELPER_EVENT_LAST, EpollHelper, EpollHelperError, EpollHelperHandler,
};
#[cfg(feature = "iommu")]
pub use self::iommu::{AccessPlatformMapping, Iommu, IommuMapping};
#[cfg(feature = "mem")]
pub use self::mem::{BlocksState, Mem, VIRTIO_MEM_ALIGN_SIZE, VirtioMemMappingSource};
#[cfg(feature = "net")]
pub use self::net::{Net, NetCtrlEpollHandler};
#[cfg(feature = "pmem")]
pub use self::pmem::Pmem;
#[cfg(feature = "rng")]
pub use self::rng::Rng;
#[cfg(feature = "vdpa")]
pub use self::vdpa::{Vdpa, VdpaDmaMapping};
#[cfg(feature = "vsock")]
pub use self::vsock::Vsock;
#[cfg(feature = "watchdog")]
pub use self::watchdog::Watchdog;

type GuestMemoryMmap = vm_memory::GuestMemoryMmap<AtomicBitmap>;
type GuestRegionMmap = vm_memory::GuestRegionMmap<AtomicBitmap>;
type MmapRegion = vm_memory::MmapRegion<AtomicBitmap>;

const DEVICE_INIT: u32 = 0x00;
const DEVICE_ACKNOWLEDGE: u32 = 0x01;
const DEVICE_DRIVER: u32 = 0x02;
const DEVICE_DRIVER_OK: u32 = 0x04;
const DEVICE_FEATURES_OK: u32 = 0x08;
const DEVICE_NEEDS_RESET: u32 = 0x40;
const DEVICE_FAILED: u32 = 0x80;

/// Marks a virtio device as `NEEDS_RESET` and notifies the guest via a config
/// change interrupt. Used when a guest induced error (corrupted virtqueue,
/// malformed descriptor chain or similar) is detected and the worker thread
/// has stopped processing the device's queues.
///
/// `context` is included verbatim in the warning log to identify the cause.
pub(crate) fn mark_device_needs_reset(
    device_status: &AtomicU8,
    interrupt_cb: &dyn self::VirtioInterrupt,
    context: std::fmt::Arguments<'_>,
) {
    log::warn!(
        "Corrupted request detected ({context}). Setting device status to 'NEEDS_RESET' and stopping processing queues until reset."
    );

    device_status.fetch_or(DEVICE_NEEDS_RESET as u8, Ordering::SeqCst);

    if let Err(e) = interrupt_cb.trigger(self::VirtioInterruptType::Config) {
        log::error!("Failed to signal config interrupt: {e:?}");
    }
}

const VIRTIO_F_RING_INDIRECT_DESC: u32 = 28;
const VIRTIO_F_RING_EVENT_IDX: u32 = 29;
const VIRTIO_F_VERSION_1: u32 = 32;
const VIRTIO_F_ACCESS_PLATFORM: u32 = 33;
const VIRTIO_F_IN_ORDER: u32 = 35;
const VIRTIO_F_ORDER_PLATFORM: u32 = 36;
#[allow(dead_code)]
const VIRTIO_F_SR_IOV: u32 = 37;
const VIRTIO_F_NOTIFICATION_DATA: u32 = 38;

#[derive(Error, Debug)]
pub enum ActivateError {
    #[error("Failed to activate virtio device")]
    BadActivate,
    #[error("Failed to clone exit event fd")]
    CloneExitEventFd(#[source] std::io::Error),
    #[error("Failed to spawn thread")]
    ThreadSpawn(#[source] std::io::Error),
    #[cfg(feature = "vhost-user")]
    #[error("Failed to setup vhost-user-fs daemon")]
    VhostUserFsSetup(#[source] vhost_user::Error),
    #[cfg(feature = "vhost-user")]
    #[error("Failed to setup vhost-user daemon")]
    VhostUserSetup(#[source] vhost_user::Error),
    #[error("Failed to create seccomp filter")]
    CreateSeccompFilter(#[source] crate::seccomp::Error),
    #[error("Failed to create rate limiter")]
    CreateRateLimiter(#[source] std::io::Error),
    #[cfg(feature = "vdpa")]
    #[error("Failed to activate the vDPA device")]
    ActivateVdpa(#[source] vdpa::Error),
}

pub type ActivateResult = std::result::Result<(), ActivateError>;

pub type DeviceEventT = u16;

#[derive(Error, Debug)]
pub enum Error {
    #[error("Failed to single used queue")]
    FailedSignalingUsedQueue(#[source] io::Error),
    #[error("I/O Error")]
    IoError(#[source] io::Error),
    #[cfg(feature = "vhost-user")]
    #[error("Failed to update memory vhost-user")]
    VhostUserUpdateMemory(#[source] vhost_user::Error),
    #[cfg(feature = "vhost-user")]
    #[error("Failed to add memory region vhost-user")]
    VhostUserAddMemoryRegion(#[source] vhost_user::Error),
    #[error("Failed to set shared memory region")]
    SetShmRegionsNotSupported,
    #[cfg(feature = "net")]
    #[error("Failed to process net queue")]
    NetQueuePair(#[source] ::net_util::NetQueuePairError),
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct TokenBucketConfig {
    pub size: u64,
    pub one_time_burst: Option<u64>,
    pub refill_time: u64,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RateLimiterConfig {
    pub bandwidth: Option<TokenBucketConfig>,
    pub ops: Option<TokenBucketConfig>,
}

impl TryInto<rate_limiter::RateLimiter> for RateLimiterConfig {
    type Error = io::Error;

    fn try_into(self) -> std::result::Result<rate_limiter::RateLimiter, Self::Error> {
        let bw = self.bandwidth.unwrap_or_default();
        let ops = self.ops.unwrap_or_default();
        rate_limiter::RateLimiter::new(
            bw.size,
            bw.one_time_burst.unwrap_or(0),
            bw.refill_time,
            ops.size,
            ops.one_time_burst.unwrap_or(0),
            ops.refill_time,
        )
    }
}

/// Return the host virtual address corresponding to the given guest address range
///
/// Convert an absolute address into an address space (GuestMemory)
/// to a host pointer and verify that the provided size defines a valid
/// range within a single memory region.
/// Return None if it is out of bounds, spans multiple regions, or has
/// zero size at an unmapped GPA.
pub fn get_host_address_range<M: GuestMemory + ?Sized>(
    mem: &M,
    addr: GuestAddress,
    size: usize,
) -> Option<*mut u8> {
    // Reject zero-length, no use of a pointer to an empty range.
    if size == 0 {
        return None;
    }
    let slice = mem.get_slice(addr, size).ok()?;
    Some(slice.ptr_guard_mut().as_ptr())
}

#[cfg(feature = "mprotect")]
unsafe extern "C" {
    pub fn pkey_free(pkeyu: c_int) -> c_int;
    pub fn pkey_set(pkeyu: c_int, rights: size_t) -> c_int;
    pub fn pkey_alloc(pkeyu: c_int, rights: size_t) -> c_int;
    pub fn pkey_mprotect(memory: *mut c_void, size: size_t, rights: c_int, pkeyu: c_int) -> c_int;
}

#[cfg(feature = "mprotect")]
pub(crate) fn allocate_pkey() -> c_int {
    // SAFETY: pkey_alloc is an FFI call with plain integer arguments.
    let pkey = unsafe { pkey_alloc(0, PKEY_ALL_ACCESS) };
    if pkey == -1 {
        log::error!("pkey_alloc failed");
    }
    pkey
}

#[cfg(feature = "mprotect")]
pub(crate) fn protect_object<T>(value: *mut T, pkey: c_int) {
    // SAFETY: caller passes a valid pointer to a page-aligned object that stays alive.
    if unsafe {
        pkey_mprotect(
            value.cast::<c_void>(),
            std::mem::size_of::<T>(),
            PROT_READ | PROT_WRITE,
            pkey,
        )
    } == -1
    {
        log::error!("pkey_mprotect failed");
    }
}

#[cfg(feature = "mprotect")]
fn set_pkey_access(pkey: c_int, rights: size_t, context: &str) {
    // SAFETY: pkey_set is an FFI call with plain integer arguments.
    if unsafe { pkey_set(pkey, rights) } == -1 {
        log::error!("pkey_set {context} failed");
    }
}

#[cfg(feature = "mprotect")]
pub(crate) struct ProtectedEpollHandler<'a, H: EpollHelperHandler> {
    handler: &'a mut H,
    pkey: c_int,
}

#[cfg(feature = "mprotect")]
impl<'a, H: EpollHelperHandler> ProtectedEpollHandler<'a, H> {
    pub(crate) fn new(handler: &'a mut H, pkey: c_int) -> Self {
        set_pkey_access(pkey, PKEY_DISABLE_ACCESS, "disable access");
        Self { handler, pkey }
    }
}

#[cfg(feature = "mprotect")]
impl<H: EpollHelperHandler> EpollHelperHandler for ProtectedEpollHandler<'_, H> {
    fn handle_event(
        &mut self,
        helper: &mut EpollHelper,
        event: &epoll::Event,
    ) -> Result<(), EpollHelperError> {
        set_pkey_access(self.pkey, PKEY_ALL_ACCESS, "all access");
        let res = self.handler.handle_event(helper, event);
        set_pkey_access(self.pkey, PKEY_DISABLE_ACCESS, "disable access");
        res
    }

    fn handle_timeout(&mut self, helper: &mut EpollHelper) -> Result<(), EpollHelperError> {
        set_pkey_access(self.pkey, PKEY_ALL_ACCESS, "all access");
        let res = self.handler.handle_timeout(helper);
        set_pkey_access(self.pkey, PKEY_DISABLE_ACCESS, "disable access");
        res
    }

    fn event_list(
        &mut self,
        helper: &mut EpollHelper,
        events: &[epoll::Event],
    ) -> Result<(), EpollHelperError> {
        set_pkey_access(self.pkey, PKEY_ALL_ACCESS, "all access");
        let res = self.handler.event_list(helper, events);
        set_pkey_access(self.pkey, PKEY_DISABLE_ACCESS, "disable access");
        res
    }
}
