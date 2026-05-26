// Copyright © 2019 Intel Corporation
//
// SPDX-License-Identifier: Apache-2.0 AND BSD-3-Clause

pub use context::{
    CompletedMigrationContext, DowntimeContext, MemoryMigrationContext, MigrationContextError,
    OngoingMigrationContext,
};
pub use vm_lifecycle::{
    MemoryRange, MemoryRangeTable, Migratable, MigratableError, Pausable, Snapshot, SnapshotData,
    Snapshottable, Transportable, UffdError, snapshot_from_id, state_from_id,
};

mod context;
pub mod protocol;
