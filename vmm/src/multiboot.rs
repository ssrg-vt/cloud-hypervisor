// Copyright 2018 Amazon.com, Inc. or its affiliates. All Rights Reserved.
// Copyright (c) 2019 Intel Corporation. All rights reserved.
// Copyright (c) 2020, Oracle and/or its affiliates.
//
// SPDX-License-Identifier: Apache-2.0 AND BSD-3-Clause

use std::io::{self, Read, Seek, SeekFrom};
use std::{mem, result};

use arch::PAGE_SIZE;
use arch::layout::{BOOT_GDT_START, BOOT_IDT_START};
use hypervisor::StandardRegisters;
use hypervisor::arch::x86::SpecialRegisters;
use hypervisor::arch::x86::gdt::{gdt_entry, segment_from_gdt};
use hypervisor::arch::x86::regs::CR0_PE;
use thiserror::Error;
use vm_memory::{Address, Bytes, GuestAddress, GuestMemory, GuestMemoryError, ReadVolatile};

use crate::GuestMemoryMmap;

const HEADER_SEARCH_SIZE: usize = 8192;
const MULTIBOOT_HEADER_MAGIC: u32 = 0x1BADB002;
const MULTIBOOT_BOOTLOADER_MAGIC: u64 = 0x2BADB002;
const MULTIBOOT_HEADER_HAS_VBE: u32 = 0x00000004;
const MULTIBOOT_HEADER_HAS_ADDR: u32 = 0x00010000;

const MULTIBOOT_INFO_SIZE: usize = 88;
const MBI_FLAGS: usize = 0;
const MBI_CMDLINE: usize = 16;
const MBI_MMAP_LEN: usize = 44;
const MBI_MMAP_ADDR: usize = 48;
const MBI_BOOTLOADER: usize = 64;

const MULTIBOOT_FLAGS_MEMORY: u32 = 1 << 0;
const MULTIBOOT_FLAGS_CMDLINE: u32 = 1 << 2;
const MULTIBOOT_FLAGS_MMAP: u32 = 1 << 6;
const MULTIBOOT_FLAGS_BOOTLOADER: u32 = 1 << 9;
const MULTIBOOT_INFO_FLAGS: u32 = MULTIBOOT_FLAGS_MEMORY
    | MULTIBOOT_FLAGS_CMDLINE
    | MULTIBOOT_FLAGS_MMAP
    | MULTIBOOT_FLAGS_BOOTLOADER;

const BOOTLOADER_NAME: &[u8] = b"Cloud-Hypervisor\0";
const BOOT_GDT_MAX: usize = 5;

#[derive(Debug, Error)]
pub enum Error {
    #[error("failed to align address to page boundary")]
    Alignment,
    #[error("failed to check GDT address")]
    CheckGdtAddr,
    #[error("failed to get CPU special registers: {0}")]
    GetSregs(#[source] hypervisor::HypervisorCpuError),
    #[error("failed to get kernel image size: {0}")]
    GetKernelImageSize(#[source] io::Error),
    #[error("invalid BSS end address")]
    InvalidBssEndAddr,
    #[error("invalid Multiboot header address")]
    InvalidHeaderAddr,
    #[error("invalid kernel image size")]
    InvalidKernelImageSize,
    #[error("invalid load address")]
    InvalidLoadAddr,
    #[error("invalid load end address")]
    InvalidLoadEndAddr,
    #[error("kernel is too large")]
    KernelTooBig,
    #[error("kernel does not contain a supported Multiboot header")]
    NotMultiboot,
    #[error("failed to read Multiboot header: {0}")]
    ReadHeader(#[source] io::Error),
    #[error("failed to load kernel image into guest memory")]
    ReadKernelImage(#[source] GuestMemoryError),
    #[error("failed to seek kernel image: {0}")]
    SeekKernelImage(#[source] io::Error),
    #[error("failed to set CPU registers: {0}")]
    SetRegs(#[source] hypervisor::HypervisorCpuError),
    #[error("failed to set CPU special registers: {0}")]
    SetSregs(#[source] hypervisor::HypervisorCpuError),
    #[error("unsupported Multiboot header flags")]
    UnsupportedMultibootFlags,
    #[error("failed to write GDT")]
    WriteGdt(#[source] GuestMemoryError),
    #[error("failed to write IDT")]
    WriteIdt(#[source] GuestMemoryError),
}

pub type Result<T> = result::Result<T, Error>;

#[derive(Clone, Copy, Debug)]
struct MultibootHeader {
    flags: u32,
    header_addr: u32,
    load_addr: u32,
    load_end_addr: u32,
    bss_end_addr: u32,
    entry_addr: u32,
}

impl MultibootHeader {
    fn find(buffer: &[u8]) -> Result<(Self, u32)> {
        for offset in (0..buffer.len().saturating_sub(48)).step_by(4) {
            let header = &buffer[offset..offset + 48];
            let magic = read_u32(header, 0);
            let flags = read_u32(header, 4);
            let checksum = read_u32(header, 8);

            if magic == MULTIBOOT_HEADER_MAGIC
                && magic.wrapping_add(flags).wrapping_add(checksum) == 0
            {
                return Ok((
                    Self {
                        flags,
                        header_addr: read_u32(header, 12),
                        load_addr: read_u32(header, 16),
                        load_end_addr: read_u32(header, 20),
                        bss_end_addr: read_u32(header, 24),
                        entry_addr: read_u32(header, 28),
                    },
                    offset as u32,
                ));
            }
        }

        Err(Error::NotMultiboot)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Multiboot {
    pub entry_addr: u64,
    pub mbi_start: u64,
}

impl Multiboot {
    pub fn load<F, M>(guest_mem: &M, kernel_cmdline: &str, kernel_image: &mut F) -> Result<Self>
    where
        F: Read + ReadVolatile + Seek,
        M: GuestMemory + ?Sized,
    {
        let image_size = kernel_image
            .seek(SeekFrom::End(0))
            .map_err(Error::GetKernelImageSize)?;
        if image_size == 0 || image_size > u32::MAX as u64 {
            return Err(Error::InvalidKernelImageSize);
        }

        kernel_image
            .seek(SeekFrom::Start(0))
            .map_err(Error::SeekKernelImage)?;

        let mut buffer = [0u8; HEADER_SEARCH_SIZE];
        let read_size = kernel_image.read(&mut buffer).map_err(Error::ReadHeader)?;
        let (header, header_start) = MultibootHeader::find(&buffer[..read_size])?;

        if header.flags & MULTIBOOT_HEADER_HAS_VBE != 0
            || header.flags & MULTIBOOT_HEADER_HAS_ADDR == 0
        {
            return Err(Error::UnsupportedMultibootFlags);
        }

        if header.header_addr < header.load_addr {
            return Err(Error::InvalidLoadAddr);
        }

        let header_file_offset = header.header_addr - header.load_addr;
        if header_file_offset > header_start {
            return Err(Error::InvalidHeaderAddr);
        }

        let kernel_text_offset = header_start - header_file_offset;
        let text_and_data_size = if header.load_end_addr == 0 {
            (image_size as u32)
                .checked_sub(kernel_text_offset)
                .ok_or(Error::InvalidKernelImageSize)?
        } else {
            header
                .load_end_addr
                .checked_sub(header.load_addr)
                .ok_or(Error::InvalidLoadEndAddr)?
        };

        header
            .load_addr
            .checked_add(text_and_data_size)
            .ok_or(Error::KernelTooBig)?;

        let kernel_size = if header.bss_end_addr == 0 {
            text_and_data_size
        } else {
            let text_end = header
                .load_addr
                .checked_add(text_and_data_size)
                .ok_or(Error::KernelTooBig)?;
            if header.bss_end_addr < text_end {
                return Err(Error::InvalidBssEndAddr);
            }
            header.bss_end_addr - header.load_addr
        };

        kernel_image
            .seek(SeekFrom::Start(kernel_text_offset as u64))
            .map_err(Error::SeekKernelImage)?;
        guest_mem
            .read_exact_volatile_from(
                GuestAddress(header.load_addr as u64),
                kernel_image,
                text_and_data_size as usize,
            )
            .map_err(Error::ReadKernelImage)?;

        let bss_size = kernel_size - text_and_data_size;
        if bss_size > 0 {
            guest_mem
                .write_slice(
                    &vec![0u8; bss_size as usize],
                    GuestAddress((header.load_addr + text_and_data_size) as u64),
                )
                .map_err(Error::ReadKernelImage)?;
        }

        let kernel_end = header.load_addr as u64 + kernel_size as u64;
        let mut cmdline = b"DummyKernelFileName ".to_vec();
        cmdline.extend_from_slice(kernel_cmdline.as_bytes());
        cmdline.push(0);

        let cmdline_addr = align_up(kernel_end, PAGE_SIZE as u64)?;
        guest_mem
            .write_slice(&cmdline, GuestAddress(cmdline_addr))
            .map_err(Error::ReadKernelImage)?;

        let bootloader_name_addr = cmdline_addr + cmdline.len() as u64;
        guest_mem
            .write_slice(BOOTLOADER_NAME, GuestAddress(bootloader_name_addr))
            .map_err(Error::ReadKernelImage)?;

        let mmap_addr = bootloader_name_addr + BOOTLOADER_NAME.len() as u64;
        let mmap = build_mmap_entry(0x100000, guest_mem.last_addr().raw_value() - 0x100000 + 1);
        guest_mem
            .write_slice(&mmap, GuestAddress(mmap_addr))
            .map_err(Error::ReadKernelImage)?;

        let mbi_addr = align_up(mmap_addr + mmap.len() as u64, PAGE_SIZE as u64)?;
        let mut mbi = [0u8; MULTIBOOT_INFO_SIZE];
        write_u32(&mut mbi, MBI_FLAGS, MULTIBOOT_INFO_FLAGS);
        write_u32(&mut mbi, MBI_CMDLINE, cmdline_addr as u32);
        write_u32(&mut mbi, MBI_BOOTLOADER, bootloader_name_addr as u32);
        write_u32(&mut mbi, MBI_MMAP_ADDR, mmap_addr as u32);
        write_u32(&mut mbi, MBI_MMAP_LEN, mmap.len() as u32);
        guest_mem
            .write_slice(&mbi, GuestAddress(mbi_addr))
            .map_err(Error::ReadKernelImage)?;

        Ok(Self {
            entry_addr: header.entry_addr as u64,
            mbi_start: mbi_addr,
        })
    }

    pub fn configure_vcpu(
        &self,
        vcpu: &dyn hypervisor::Vcpu,
        guest_mem: &GuestMemoryMmap,
    ) -> Result<()> {
        let mut sregs: SpecialRegisters = vcpu.get_sregs().map_err(Error::GetSregs)?;
        configure_segments_and_sregs(guest_mem, &mut sregs)?;
        vcpu.set_sregs(&sregs).map_err(Error::SetSregs)?;

        let mut regs: StandardRegisters = vcpu.create_standard_regs();
        regs.set_rax(MULTIBOOT_BOOTLOADER_MAGIC);
        regs.set_rbx(self.mbi_start);
        regs.set_rip(self.entry_addr);
        regs.set_rsp(guest_mem.last_addr().raw_value());
        regs.set_rflags(0x2);
        vcpu.set_regs(&regs).map_err(Error::SetRegs)
    }
}

fn configure_segments_and_sregs(mem: &GuestMemoryMmap, sregs: &mut SpecialRegisters) -> Result<()> {
    let gdt_table = [
        gdt_entry(0, 0, 0),
        gdt_entry(0xc09a, 0, 0xffff_ffff),
        gdt_entry(0xc092, 0, 0xffff_ffff),
        gdt_entry(0x009e, 0, 0x0fff_ffff),
        gdt_entry(0x0092, 0, 0x0fff_ffff),
    ];

    write_gdt_table(&gdt_table, mem)?;
    sregs.gdt.base = BOOT_GDT_START.raw_value();
    sregs.gdt.limit = mem::size_of_val(&gdt_table) as u16 - 1;

    write_idt_value(0, mem)?;
    sregs.idt.base = BOOT_IDT_START.raw_value();
    sregs.idt.limit = mem::size_of::<u64>() as u16 - 1;

    let code_seg = segment_from_gdt(gdt_table[1], 1);
    let data_seg = segment_from_gdt(gdt_table[2], 2);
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

fn write_gdt_table(table: &[u64], guest_mem: &GuestMemoryMmap) -> Result<()> {
    for (index, entry) in table.iter().enumerate().take(BOOT_GDT_MAX) {
        let addr = guest_mem
            .checked_offset(BOOT_GDT_START, index * mem::size_of::<u64>())
            .ok_or(Error::CheckGdtAddr)?;
        guest_mem.write_obj(*entry, addr).map_err(Error::WriteGdt)?;
    }
    Ok(())
}

fn write_idt_value(val: u64, guest_mem: &GuestMemoryMmap) -> Result<()> {
    guest_mem
        .write_obj(val, BOOT_IDT_START)
        .map_err(Error::WriteIdt)
}

fn build_mmap_entry(base_addr: u64, length: u64) -> [u8; 24] {
    let mut entry = [0u8; 24];
    write_u32(&mut entry, 0, 20);
    write_u64(&mut entry, 4, base_addr);
    write_u64(&mut entry, 12, length);
    write_u32(&mut entry, 20, 1);
    entry
}

fn align_up(addr: u64, align: u64) -> Result<u64> {
    if !align.is_power_of_two() {
        return Err(Error::Alignment);
    }
    Ok(addr.next_multiple_of(align))
}

fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn write_u32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn write_u64(bytes: &mut [u8], offset: usize, value: u64) {
    bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}
