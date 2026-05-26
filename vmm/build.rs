// Copyright © 2026 The Cloud Hypervisor Authors
//
// SPDX-License-Identifier: Apache-2.0

fn main() {
    println!("cargo::rustc-check-cfg=cfg(fuzzing)");

    let has_kvm = std::env::var_os("CARGO_FEATURE_KVM").is_some();
    let has_mshv = std::env::var_os("CARGO_FEATURE_MSHV").is_some();

    if !has_kvm && !has_mshv {
        eprintln!(
            "error: cloud-hypervisor minimal builds must select at least one hypervisor backend feature, such as `kvm` or `mshv`. For a small KVM build, use `--no-default-features --features kvm,virtio-block,virtio-net,block-raw`."
        );
        std::process::exit(1);
    }
}
