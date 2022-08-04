// Copyright © 2020, Oracle and/or its affiliates.
// Copyright (c) 2019 Intel Corporation. All rights reserved.
// Copyright 2018 Amazon.com, Inc. or its affiliates. All Rights Reserved.
//
// Copyright 2017 The Chromium OS Authors. All rights reserved.
// Use of this source code is governed by a BSD-style license that can be
// found in the LICENSE-BSD-3-Clause file.
//
// SPDX-License-Identifier: Apache-2.0 AND BSD-3-Clause

use arch::PAGE_SIZE;
use byteorder::{ByteOrder, LittleEndian};
use hypervisor::arch::x86::gdt::{gdt_entry, segment_from_gdt};
use hypervisor::arch::x86::regs::*;
use hypervisor::x86_64::{SpecialRegisters, StandardRegisters};
use hypervisor::HypervisorCpuError;
//#![cfg(all(feature = "elf", any(target_arch = "x86", target_arch = "x86_64")))]
use remain::sorted;
use std::io::{self, Read, Seek, SeekFrom};
use std::mem;
use std::mem::size_of;
use std::result;
use std::sync::Arc;
use thiserror::Error;
use vm_memory::{
    Address, Bytes, GuestAddress, GuestMemory, GuestMemoryError,
};

use crate::GuestMemoryMmap;
use arch::layout::{BOOT_GDT_START, BOOT_IDT_START};

#[sorted]
#[derive(Error, Debug)]
pub enum Error {
    #[error("Falied to align address to page boundary")]
    AlignmentFailed,
    #[error("Failed to check the GDT address")]
    CheckGdtAddr,
    #[error("Failed to configure CPU registers: {0}")]
    ConfigureCpu(#[source] HypervisorCpuError),
    #[error("Failed to deserialize mmap info: {0}")]
    DeserializeMmap(#[source] serde_json::Error),
    #[error("Failed to seek to kernel file end {0}")]
    GetKernelImageSize(#[source] io::Error),
    #[error("Invalid BSS end address")]
    InvalidBssEndAddr,
    #[error("Invalid header address")]
    InvalidHeaderAddr,
    #[error("Invalid kernel file size")]
    InvalidKernelImageSize,
    #[error("Invalid load address")]
    InvalidLoadAddr,
    #[error("Invalid load end address")]
    InvalidLoadEndAddr,
    #[error("Not enough space to fit kernel")]
    KernelTooBig,
    #[error("Not multiboot header")]
    NotMultiboot,
    #[error("Failed to read in multiboot headers {0}")]
    ReadElfHeader(#[source] io::Error),
    #[error("Failed to read in header {0}")]
    ReadHeader(#[source] io::Error),
    #[error("Failed to read in kernel image")]
    ReadKernelImage(#[source] vm_memory::GuestMemoryError),
    #[error("Failed to read in metadata {0}")]
    ReadMetadata(#[source] io::Error),
    #[error("Failed to seek in multiboot elf headers {0}")]
    SeekElfStart(#[source] io::Error),
    #[error("Failed to seek in multiboot headers {0}")]
    SeekHeaderStart(#[source] io::Error),
    #[error("Failed to set CPU registers: {0}")]
    SetRegister(#[source] HypervisorCpuError),
    #[error("Unsupported multiboot flags")]
    UnsupportedMultibootFlags,
    #[error("Failed to write GDT")]
    WriteGdt(GuestMemoryError),
    #[error("Failed to write IDT")]
    WriteIdt(GuestMemoryError),
}

pub type Result<T> = std::result::Result<T, Error>;

const HEADER_SEARCH_SIZE: usize = 8192;
const MULTIBOOT_HEADER_MAGIC: u32 = 0x1BADB002;
const MULTIBOOT_HEADER_HAS_VBE: u32 = 0x00000004;
const MULTIBOOT_HEADER_HAS_ADDR: u32 = 0x00010000;

/* Multiboot info */
const MBI_FLAGS: usize = 0;
//const MBI_MEM_LOWER: usize = 4;
//const MBI_MEM_UPPER: usize = 8;
//const MBI_BOOT_DEVICE: usize = 12;
const MBI_CMDLINE: usize = 16;
//const MBI_MODS_COUNT: usize = 20;
//const MBI_MODS_ADDR: usize = 24;
const MBI_MMAP_LEN: usize = 44;
const MBI_MMAP_ADDR: usize = 48;
const MBI_BOOTLOADER: usize = 64;

const MMAP_SIZE: usize = 24;
const MULTIBOOT_INFO_SIZE: usize = 88;

const MULTIBOOT_FLAGS_MEMORY: u32 = 1 << 0;
//const MULTIBOOT_FLAGS_BOOT_DEVICE: u32 = 1 << 1;
const MULTIBOOT_FLAGS_CMDLINE: u32 = 1 << 2;
//const MULTIBOOT_FLAGS_MODULES: u32 = 1 << 3;
const MULTIBOOT_FLAGS_MMAP: u32 = 1 << 6;
const MULTIBOOT_FLAGS_BOOTLOADER: u32 = 1 << 9;

const MULTIBOOT_INFO_FLAGS: u32 = MULTIBOOT_FLAGS_MEMORY
    | MULTIBOOT_FLAGS_CMDLINE
    | MULTIBOOT_FLAGS_MMAP
    | MULTIBOOT_FLAGS_BOOTLOADER;

const BOOTLOADER_NAME: &str = "Cloud-Hypervisor\0";
//const ADDR_E820_MAP: u32 = 0x9000;

const BOOT_GDT_MAX: usize = 5;
#[repr(packed)]
#[derive(Default, Debug, Clone, Copy)]
struct MultibootHeader {
    pub magic: u32,
    pub flags: u32,
    pub checksum: u32,
    pub header_addr: u32,
    pub load_addr: u32,
    pub load_end_addr: u32,
    pub bss_end_addr: u32,
    pub entry_addr: u32,
    pub _mode_type: u32,
    pub _width: u32,
    pub _height: u32,
    pub _depth: u32,
}

impl MultibootHeader {
    pub fn find_header(buffer: &mut [u8], read_size: usize) -> Result<(MultibootHeader, u32)> {
        let mut i = 0;
        let mut checksum: u32;
        let mut chunk: &mut [u8];
        let mut header: MultibootHeader;

        while i < read_size - 48 {
            chunk = &mut buffer[i..i + mem::size_of::<MultibootHeader>()];
            header = unsafe { *(chunk.as_ptr() as *mut MultibootHeader) };
            if header.magic == MULTIBOOT_HEADER_MAGIC {
                checksum = header.checksum.wrapping_add(header.flags);
                checksum = checksum.wrapping_add(0x1BADB002);
                if checksum == 0 {
                    return Ok((header, i as u32));
                }
            }
            i += 4;
        }

        Err(Error::NotMultiboot)
    }
}

#[repr(packed)]
#[derive(Clone, Copy, Debug)]
pub struct MmapInfo {
    _size: u32,
    _base_addr: u64,
    _length: u64,
    _map_type: u32,
}

impl MmapInfo {
    /// Converts the header structure into a buffer
    fn get_mmap_as_buffer(&self, buffer: &mut [u8; MMAP_SIZE as usize]) {
        let reference = unsafe {
            std::slice::from_raw_parts(self as *const MmapInfo as *const u8, MMAP_SIZE as usize)
        };
        *buffer = reference.try_into().unwrap();
    }

    pub fn new(size: u32, base_addr: u64, length: u64, map_type: u32) -> MmapInfo {
        MmapInfo {
            _size: size,
            _base_addr: base_addr,
            _length: length,
            _map_type: map_type,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Multiboot {
    pub entry_addr: u64,
    pub mbi_start: u64,
}

impl Multiboot {
    pub fn load<F, M: GuestMemory>(
        guest_mem: &M,
        kernel_cmdline: &str,
        kernel_image: &mut F,
    ) -> Result<Multiboot>
    where
        F: Read + Seek,
    {
        let mut buffer = [0u8; HEADER_SEARCH_SIZE];
        // Get kernel file size
        let image_size = kernel_image
            .seek(SeekFrom::End(0))
            .map_err(Error::GetKernelImageSize)?;

        assert_ne!(0, image_size);

        kernel_image
            .seek(SeekFrom::Start(0))
            .map_err(Error::SeekHeaderStart)?;

        let read_size = kernel_image.read(&mut buffer).map_err(Error::ReadHeader)?;
        let (mbh, header_start) = MultibootHeader::find_header(&mut buffer, read_size)?;

        let mem_kernel_offset: u32;
        let mem_kernel_end: u32;
        let mem_multiboot_info_offset: u64;

        if mbh.flags & MULTIBOOT_HEADER_HAS_VBE == 0u32
            && mbh.flags & MULTIBOOT_HEADER_HAS_ADDR != 0u32
        {
            if mbh.header_addr < mbh.load_addr {
                return Err(Error::InvalidLoadAddr);
            }

            if mbh.header_addr - mbh.load_addr > header_start {
                return Err(Error::InvalidHeaderAddr);
            }

            mem_kernel_offset = mbh.load_addr;
            let kernel_text_offset = header_start - (mbh.header_addr - mbh.load_addr);

            let text_and_data_size:u32 = if mbh.load_end_addr == 0 {
                if (image_size as u32) < kernel_text_offset {
                    return Err(Error::InvalidKernelImageSize);
                }
                image_size as u32 - kernel_text_offset
            } else {
                if mbh.load_end_addr < mbh.load_addr {
                    return Err(Error::InvalidLoadEndAddr);
                }
                mbh.load_end_addr - mbh.load_addr
            };

            // Check if the kernel is bigger than 32bit int max
            if text_and_data_size.checked_add(mbh.load_addr) == None {
                return Err(Error::KernelTooBig);
            }

            let kernel_size: u32;
            if mbh.bss_end_addr == 0 {
                kernel_size = text_and_data_size;
            } else if mbh.bss_end_addr < mbh.load_addr + text_and_data_size {
                return Err(Error::InvalidBssEndAddr);
            } else {
                kernel_size = mbh.bss_end_addr - mbh.load_addr;
            }
            mem_kernel_end = mem_kernel_offset + kernel_size;

            // move the file pointer to the start of text segment at kernel image
            kernel_image
                .seek(SeekFrom::Start(kernel_text_offset as u64))
                .map_err(Error::SeekHeaderStart)?;

            // copy text and data segment from kernel image to guest memory
            guest_mem
                .read_exact_from(
                    GuestAddress(mem_kernel_offset as u64), // most likely to be GuestAddress, DOUBLE CHECK if does not work
                    kernel_image,
                    text_and_data_size as usize,
                )
                .map_err(Error::ReadKernelImage)?;

            let bss_size = kernel_size - text_and_data_size;
            let mem_bss_start_offset = mem_kernel_offset + text_and_data_size;

            // zero the .bss section --> memset(bss_start, 0, bss_size) in C
            let bss_slice: &mut [u8];
            let bss_ptr = guest_mem
                .get_slice(GuestAddress(mem_bss_start_offset as u64), bss_size as usize)
                .map_err(Error::ReadKernelImage)?
                .as_ptr();
            unsafe {
                bss_slice = std::slice::from_raw_parts_mut(bss_ptr, bss_size as usize);
            };
            bss_slice.fill(0);

            // buffer to construct multiboot info
            let mut multiboot_info = [0u8; MULTIBOOT_INFO_SIZE];
            // Write multiboot info flags to the multoboot info buffer
            LittleEndian::write_u32(
                &mut multiboot_info[MBI_FLAGS..MBI_FLAGS + 4],
                MULTIBOOT_INFO_FLAGS as u32,
            );

            // initialize a string with kernel filename
            // TODO: retrieve the actual kernel filename
            let mut cmdline_string: String = String::from("DummyKernelFileName");
            // add kernel cmdline to it
            cmdline_string.push_str(kernel_cmdline);
            cmdline_string.push('\0'); // to force as_bytes() to include null character during conversion
            let mem_cmdline_offset = align_up(mem_kernel_end as u64, PAGE_SIZE as u64)?;

            // Wrtie cmdline to guest memory
            guest_mem
                .read_exact_from(
                    GuestAddress(mem_cmdline_offset),
                    &mut cmdline_string.as_bytes(),
                    cmdline_string.len(), // extra 1 for the Null at the string end
                )
                .map_err(Error::ReadKernelImage)?;

            // Write the cmdline location at the guest memroy to the multiboot_info buffer
            LittleEndian::write_u32(
                &mut multiboot_info[MBI_CMDLINE..MBI_CMDLINE + 4],
                mem_cmdline_offset as u32,
            );

            // Write the bootloader name to the guest memory
            let mem_bootloader_name_offset = mem_cmdline_offset + cmdline_string.len() as u64 + 1;
            guest_mem
                .read_exact_from(
                    GuestAddress(mem_bootloader_name_offset),
                    &mut BOOTLOADER_NAME.as_bytes(),
                    BOOTLOADER_NAME.len(),
                )
                .map_err(Error::ReadKernelImage)?;

            // Write the bootloader name location at the guest memroy to the multiboot_info buffer
            LittleEndian::write_u32(
                &mut multiboot_info[MBI_BOOTLOADER..MBI_BOOTLOADER + 4],
                mem_bootloader_name_offset as u32,
            );

            let mmap_info = MmapInfo::new(
                (size_of::<MmapInfo>() - size_of::<u32>()) as u32,
                0x100000, // 1MB
                guest_mem.last_addr().raw_value() - 0x100000 + 1,
                1u32,
            );

            let mut mmap_buffer = [0; MMAP_SIZE];
            mmap_info.get_mmap_as_buffer(&mut mmap_buffer);
            let mem_mmap_info_offset =
                mem_bootloader_name_offset + BOOTLOADER_NAME.len() as u64 + 1;
            guest_mem
                .read_exact_from(
                    GuestAddress(mem_mmap_info_offset),
                    &mut mmap_buffer.as_ref(),
                    size_of::<MmapInfo>(),
                )
                .map_err(Error::ReadKernelImage)?;

            // Write the mmap address location at the guest memroy to the multiboot_info buffer
            LittleEndian::write_u32(
                &mut multiboot_info[MBI_MMAP_ADDR..MBI_MMAP_ADDR + 4],
                mem_mmap_info_offset as u32,
            );

            // Write the mmap info length at the guest memroy to the multiboot_info buffer
            LittleEndian::write_u32(
                &mut multiboot_info[MBI_MMAP_LEN..MBI_MMAP_LEN + 4],
                size_of::<MmapInfo>() as u32,
            );

            // Wrtie multiboot info buffer to guest memory
            mem_multiboot_info_offset = align_up(
                mem_mmap_info_offset + size_of::<MmapInfo>() as u64,
                PAGE_SIZE as u64,
            )?;
            guest_mem
                .read_exact_from(
                    GuestAddress(mem_multiboot_info_offset),
                    &mut multiboot_info.as_ref(),
                    MULTIBOOT_INFO_SIZE,
                )
                .map_err(Error::ReadKernelImage)?;

            return Ok(Multiboot {
                mbi_start: mem_multiboot_info_offset,
                entry_addr: mbh.entry_addr as u64,
            });
        }
        Err(Error::UnsupportedMultibootFlags)
    }

    pub fn configure_segments_and_sregs(
        &mut self,
        mem: &GuestMemoryMmap,
        sregs: &mut SpecialRegisters,
    ) -> Result<()> {
        let gdt_table: [u64; BOOT_GDT_MAX as usize] = {
            // Configure GDT entries as specified by PVH boot protocol
            [
                gdt_entry(0, 0, 0),               // NULL
                gdt_entry(0xc09a, 0, 0xffffffff), // CODE
                gdt_entry(0xc092, 0, 0xffffffff), // DATA
                gdt_entry(0x009e, 0, 0x0fffffff), // CODE
                gdt_entry(0x0092, 0, 0x0fffffff), // DATA
            ]
        };

        let code_seg = segment_from_gdt(gdt_table[1], 1);
        let data_seg = segment_from_gdt(gdt_table[2], 2);

        // Write segments
        write_gdt_table(&gdt_table[..], mem)?;
        sregs.gdt.base = BOOT_GDT_START.raw_value();
        sregs.gdt.limit = mem::size_of_val(&gdt_table) as u16 - 1;

        write_idt_value(0, mem)?;
        sregs.idt.base = BOOT_IDT_START.raw_value();
        sregs.idt.limit = mem::size_of::<u64>() as u16 - 1;

        sregs.cs = code_seg;
        sregs.ds = data_seg;
        sregs.es = data_seg;
        sregs.fs = data_seg;
        sregs.gs = data_seg;
        sregs.ss = data_seg;

        sregs.cr0 = CR0_PE;
        sregs.cr4 = 0;

        Ok(())
    }

    pub fn setup_regs(
        &mut self,
        vcpu: &Arc<dyn hypervisor::Vcpu>,
        boot_ip: u64,
        guest_mem: &GuestMemoryMmap,
    ) -> Result<()> {
        let regs = StandardRegisters {
            rax: 0x000000002BADB002u64,
            rbx: self.mbi_start,
            rip: boot_ip,
            rsp: guest_mem.last_addr().raw_value(),
            rflags: 0x0000000000000002u64, //bit 1 is always 1 as per x86 spec
            ..Default::default()
        };
        vcpu.set_regs(&regs).map_err(Error::SetRegister)
    }

    pub fn configure_cpu(
        &mut self,
        vcpu: &Arc<dyn hypervisor::Vcpu>,
        guest_mem: &GuestMemoryMmap,
    ) -> Result<()> {
        //vcpu.set_msrs(&hypervisor::x86_64::boot_msr_entries())
        //.map_err(Error::CpuError)?;

        let mut sregs = vcpu.get_sregs().map_err(Error::ConfigureCpu)?;
        self.configure_segments_and_sregs(guest_mem, &mut sregs)?;
        vcpu.set_sregs(&sregs).map_err(Error::ConfigureCpu)?;
        self.setup_regs(vcpu, self.entry_addr, guest_mem)?;

        Ok(())
    }
}

fn write_gdt_table(table: &[u64], guest_mem: &GuestMemoryMmap) -> Result<()> {
    let boot_gdt_addr = BOOT_GDT_START;
    for (index, entry) in table.iter().enumerate() {
        let addr = guest_mem
            .checked_offset(boot_gdt_addr, index * mem::size_of::<u64>())
            .ok_or(Error::CheckGdtAddr)?;
        guest_mem.write_obj(*entry, addr).map_err(Error::WriteGdt)?;
    }
    Ok(())
}

fn write_idt_value(val: u64, guest_mem: &GuestMemoryMmap) -> Result<()> {
    let boot_idt_addr = BOOT_IDT_START;
    guest_mem
        .write_obj(val, boot_idt_addr)
        .map_err(Error::WriteIdt)
}

/// Align address upwards. Adapted from x86_64 crate:
/// https://docs.rs/x86_64/latest/x86_64/addr/fn.align_up.html
///
/// Returns the smallest x with alignment `align` so that x >= addr if the alignment is a power of
/// 2, or an error otherwise.
fn align_up(addr: u64, align: u64) -> result::Result<u64, Error> {
    if !align.is_power_of_two() {
        return Err(Error::AlignmentFailed);
    }
    let align_mask = align - 1;
    if addr & align_mask == 0 {
        Ok(addr) // already aligned
    } else {
        // Safe to unchecked add because this can be at maximum `2^64` - 1, which is not
        // overflowing.
        Ok((addr | align_mask) + 1)
    }
}
