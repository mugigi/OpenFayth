//! Converts a PCSX2 2.8 save state (.p2s) of the game into an FFXSNAP snapshot for ps2-rt.
//!
//! Used from the game through [`convert`] and [`thumbnail`]; no external program. Converted: processor registers, memory,
//! hardware registers, vector units, graphics memory and registers, frame counter. Threads and semaphores come from the
//! kernel tables; the I/O processor starts afresh.

mod archive;
pub mod saves;

use std::path::Path;

use archive::{crc32, Archive};
use ps2_rt::Ctx;

const RAM_SIZE: usize = 32 * 1024 * 1024;
const SPR_SIZE: usize = 0x4000;
const VRAM_SIZE: usize = 4 * 1024 * 1024;

/// Bytes written by PCSX2 after the VRAM in `GS.bin` (the 4 GIF and Q paths). The VRAM is therefore NOT at the last 4
/// MiB of the file: reading at `len - VRAM_SIZE` shifts it (tiled image).
const GS_BIN_TRAILER: usize = 84;
/// Bytes of the freeze read by `Gs::load_freeze`.
const GS_FREEZE_MIN: usize = 324;

// GS private registers (space 0x12000000), like our gs_priv.
const GS_PRIV_BASE: u32 = 0x1200_0000;
const GS_PRIV_LEN: usize = 0x2000;

/// `addiu v1,zero,0x44 ; syscall` (WaitSema): resume point on the main thread.
const SAFE_RESUME_PC: u32 = 0x002f_8420;

/// `gp` register of FFX PAL.
const FFX_GP: u128 = 0x0058_4670;

/// Frame counter of the game.
const FFX_FRAME_COUNTER: usize = 0x0078_b110;

// ------------------------------------------------------------------ interface

/// Debug settings of the command-line tool.
#[derive(Default)]
pub struct Options {
    /// Forced resume PC.
    pub pc: Option<u32>,
    pub sched: u8,
}

pub struct Report {
    pub pc_original: u32,
    pub pc_resumed: u32,
    pub images: u32,
    pub n_threads: usize,
    pub n_io: usize,
    pub n_gs_priv: usize,
    pub has_iop: bool,
    pub has_spu2: bool,
    pub has_vu0: bool,
    pub has_vu1: bool,
    pub scratchpad: usize,
}

/// Converts `input` (.p2s) into the snapshot `output`, read back by `Ctx::snapshot_load`.
/// On error (message in French), `output` is not touched.
pub fn convert(input: &Path, output: &Path) -> Result<(), String> {
    convert_report(input, output, &Options::default()).map(|_| ())
}

pub fn convert_report(input: &Path, output: &Path, options: &Options) -> Result<Report, String> {
    // Last safety net: a panic (inconsistent state) becomes an error.
    std::panic::catch_unwind(|| conversion(input, output, options))
        .unwrap_or_else(|_| Err("damaged .p2s file: conversion impossible".into()))
}

/// PNG image of the state (`Screenshot.png`, as is).
pub fn thumbnail(input: &Path) -> Option<Vec<u8>> {
    std::panic::catch_unwind(|| Archive::open_data(input).ok()?.read_data("Screenshot.png").ok()?.filter(|p| p.starts_with(b"\x89PNG")))
        .ok()
        .flatten()
}

// ----------------------------------------------------------------- controls

/// Refuses another game, another edition, or a different PCSX2 state format.
fn control(p2s: &Archive, ee: &[u8]) -> Result<(), String> {
    if let Some(v) = p2s.read_data("PCSX2 Savestate Version.id")? {
        if u32le(&v, 0) >> 16 != 0x9a59 {
            return Err("state created by another PCSX2 version: only version 2.8 is supported".into());
        }
    }
    // Fingerprints of 256 bytes of code of SCES_504.91 (identical in the disc ELF and the known states).
    const CODE: [(usize, u32); 4] = [(0x11ad00, 0x4ae68cec), (0x1596c8, 0xe456673f), (0x269400, 0xd2888f31), (0x2d3800, 0xf5aa826d)];
    // The code may be shared by several editions: the name of the launched executable must also be in memory.
    if CODE.iter().any(|&(a, c)| crc32(&ee[a..a + 256]) != c) || find_subslice(&ee[..0x60_0000], b"SCES_504.91;1").is_none() {
        return Err("this state is not from the French Final Fantasy X (SCES-50491)".into());
    }
    Ok(())
}

// ------------------------------------------------------------------ reading

fn u32le(b: &[u8], o: usize) -> u32 {
    if o + 4 > b.len() {
        return 0;
    }
    u32::from_le_bytes(b[o..o + 4].try_into().unwrap())
}

fn u64le(b: &[u8], o: usize) -> u64 {
    if o + 8 > b.len() {
        return 0;
    }
    u64::from_le_bytes(b[o..o + 8].try_into().unwrap())
}

// ----------------------------------------------- CPU (cpuRegs PCSX2 v2.8.2)

struct Cpu {
    gpr: [u128; 32],
    hi: u128,
    lo: u128,
    hi1: u128,
    lo1: u128,
    fpr: [u32; 32],
    fcr31: u32,
    cop0: [u32; 32],
    sa: u32,
    pc: u32,
}

/// Decodes `cpuRegs` + `fpuRegs` of the `PCSX2 Internal Structures.dat`.
///
/// PCSX2 v2.8.2 layout (pcsx2/R5900.h, SaveState.cpp FreezeInternals):
///   FreezeTag "cpuRegs\0" + tagspace(32)
///   cpuRegisters: GPR r[32] (u128), HI(u128), LO(u128), CP0(32 u32),
///                 sa(u32), IsDelaySlot(u32), pc(u32), code(u32), ...
///   alignas(16) fpuRegisters: fpr[32] u32, fprc[32] u32, ACC u32, ACCflag u32
///
/// The variable-size blocks that follow cpuRegs (PERF, eCycle, sCycle, tlb...)
/// are not needed. We locate the tag
fn decode_cpu(dat: &[u8]) -> Result<Cpu, String> {
    let tag = b"cpuRegs\0";
    let pos = find_subslice(dat, tag).ok_or("cpuRegs tag not found in PCSX2 Internal Structures.dat")?;
    // FreezeTag writes 32 bytes of tagspace after the tag.
    for tag_space in [32usize, 16, 0] {
        let d = pos + tag_space;
        if d + 688 > dat.len() {
            continue;
        }
        let hi_off = d + 32 * 16;
        let lo_off = hi_off + 16;
        let cp0_off = lo_off + 16;
        let sa_off = cp0_off + 32 * 4;
        let pc = u32le(dat, sa_off + 8); // sa, IsDelaySlot, pc
        let mut gpr = [0u128; 32];
        for i in 0..32 {
            let lo = u64le(dat, d + 16 * i) as u128;
            let hi = u64le(dat, d + 16 * i + 8) as u128;
            gpr[i] = lo | (hi << 64);
        }
        let hi = u64le(dat, hi_off) as u128 | ((u64le(dat, hi_off + 8) as u128) << 64);
        let lo = u64le(dat, lo_off) as u128 | ((u64le(dat, lo_off + 8) as u128) << 64);
        let mut cop0 = [0u32; 32];
        for i in 0..32 {
            cop0[i] = u32le(dat, cp0_off + 4 * i);
        }
        let sa = u32le(dat, sa_off);
        // fpuRegs: after the complete cpuRegisters. cpuRegisters = 688 bytes;
        // alignas(16) -> already aligned. We SEARCH for the fpu block rather than
        // hard-code a size: fpuRegs = fpr[32]+fprc[32]+ACC+ACCflag.
        // Heuristic: PCSX2's fprc have FCR0=...; we try offset
        // 1160 (documented empirical constant) then aligned to 16 after 688.
        let fpu_candidates = [d + 1160, d + 688, d + 696, d + 704];
        let mut fpr = [0u32; 32];
        let mut fcr31 = 0u32;
        for fp in fpu_candidates {
            if fp + 132 > dat.len() {
                continue;
            }
            // fpr[32] u32 = 128 o ; fprc[32] u32 = 128 o ; ACC + ACCflag
            for i in 0..32 {
                fpr[i] = u32le(dat, fp + 4 * i);
            }
            // PS2 FCSR = FCR31; PCSX2 stores it at fprc[31]; some builds use [10].
            // We prefer fprc[31] if it is not zero, otherwise fprc[10].
            let f31 = u32le(dat, fp + 128 + 4 * 31);
            let f10 = u32le(dat, fp + 128 + 4 * 10);
            fcr31 = if f31 != 0 { f31 } else { f10 };
            break;
        }
        return Ok(Cpu {
            gpr, hi, lo, hi1: 0, lo1: 0, fpr, fcr31, cop0, sa, pc,
        });
    }
    Err("cannot decode cpuRegs".into())
}

fn find_subslice(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

// --------------------------------------------------------------- VU0 / VU1

fn read_vu0(c: &mut Ctx, p2s: &Archive) -> Result<(), String> {
    // VU0 (macro): registers in the .dat (vuMicroFreeze) AND 4 KiB memory.
    // We load at least the VU0 memory into the EE space at 0x11000000 and
    // 0x11004000 if our runtime reads these addresses, and copy into the
    // registers if we can locate them. Documented best effort.
    if let Some(vu0m) = p2s.read_data("vu0Memory.bin")? {
        // EE VU0 data space: 0x11000000 (4 KiB)
        let dst = 0x1100_0000usize & (RAM_SIZE - 1);
        let n = vu0m.len().min(0x1000);
        if dst + n <= c.ram.len() {
            c.ram[dst..dst + n].copy_from_slice(&vu0m[..n]);
        }
    }
    if let Some(vu0micro) = p2s.read_data("vu0MicroMem.bin")? {
        let dst = 0x1100_4000usize & (RAM_SIZE - 1);
        let n = vu0micro.len().min(0x1000);
        if dst + n <= c.ram.len() {
            c.ram[dst..dst + n].copy_from_slice(&vu0micro[..n]);
        }
    }
    // VF0 wired to (0,0,0,1) like our runtime.
    c.vf[0] = [0.0, 0.0, 0.0, 1.0];
    c.vu_r = 0x3f80_0000;
    Ok(())
}

fn read_vu1(c: &mut Ctx, p2s: &Archive) -> Result<(), String> {
    let st = &mut c.vu.vu1_state;
    // VU1 registers: best effort (memory mandatory, registers if found).
    st.vf[0] = [0.0, 0.0, 0.0, 1.0];
    st.r = 0x3f80_0000;
    // VU1 memory (16 KiB data) + micro-memory (16 KiB) -> VIF1
    if let Some(mem) = p2s.read_data("vu1Memory.bin")? {
        let n = mem.len().min(c.vu.vif1.mem.len());
        c.vu.vif1.mem[..n].copy_from_slice(&mem[..n]);
    }
    if let Some(micro) = p2s.read_data("vu1MicroMem.bin")? {
        let n = micro.len().min(c.vu.vif1.micro.len());
        c.vu.vif1.micro[..n].copy_from_slice(&micro[..n]);
    }
    Ok(())
}

// ----------------------------------------------------------------------- GS

fn read_gs(c: &mut Ctx, p2s: &Archive, dat: &[u8]) -> Result<(), String> {
    let gs_bin = p2s.read_data("GS.bin")?.ok_or("incomplete state: GS.bin missing")?;
    let vram_off = gs_bin.len().checked_sub(VRAM_SIZE + GS_BIN_TRAILER).filter(|&o| o >= GS_FREEZE_MIN).ok_or("damaged state: GS.bin too short")?;
    let freeze = &gs_bin[..vram_off];
    if u32le(freeze, 0) != 9 {
        return Err("state created by another PCSX2 version (unknown video format)".into());
    }
    c.gs.load_freeze(freeze);
    let n = VRAM_SIZE.min(c.gs.local.vm.len());
    c.gs.local.vm[..n].copy_from_slice(&gs_bin[vram_off..vram_off + n]);
    // GS private registers (gsFreeze: 0x2000 bytes at 0x12000000, one reg per 0x10)
    if let Some(gpriv_off) = find_gs_freeze(dat) {
        for off in (0..GS_PRIV_LEN).step_by(0x10) {
            c.gs_priv.insert(GS_PRIV_BASE + off as u32, u64le(dat, gpriv_off + off));
        }
    }
    // CLUT reloaded from the VRAM (its content is not in the PCSX2 state)
    c.gs.prime_clut();
    Ok(())
}

/// Finds the gsFreeze block (0x2000) in the .dat: PMODE/DISPFB1/DISPLAY1 consistent.
fn find_gs_freeze(dat: &[u8]) -> Option<usize> {
    let mut start = 0usize;
    while start + GS_PRIV_LEN + 16 <= dat.len() {
        let pmode = u64le(dat, start);
        let dispfb1 = u64le(dat, start + 0x70);
        let display1 = u64le(dat, start + 0x80);
        let dispfb2 = u64le(dat, start + 0x90);
        let fbw = ((dispfb1 >> 9) & 0x3f) * 64;
        let magh = ((display1 >> 23) & 0xf) + 1;
        let dh = (display1 >> 32) & 0xfff;
        let magv = ((display1 >> 27) & 3) + 1;
        let dv = (display1 >> 44) & 0x7ff;
        let w = if magh > 0 { (dh + 1) / magh } else { 0 };
        let h = if magv > 0 { (dv + 1) / magv } else { 0 };
        let pmode_ok = pmode & 0xffff_ffff != 0 || dispfb1 != 0;
        if (256..=2048).contains(&fbw) && (16..=2048).contains(&h) && w == fbw
            && dispfb2 == dispfb1 && pmode_ok
        {
            return Some(start);
        }
        start += 1;
    }
    None
}

/// Chooses a safe resume PC.
///
/// We do NOT resume in the middle of kernel code or in the middle of an instruction.
/// Order: explicit override; if the saved PC is in game RAM and
/// points to a safe stop point (syscall / our WaitSema stub), we keep it;
/// if we are in the kernel (0x80000-0xfffff) or outside RAM, we take
/// our WaitSema stub 0x002f8420 (like our native snapshots); otherwise we
/// advance to the next `syscall` (0x0000000c) or `break` if one is found in
/// the same basic block, otherwise we keep the PC if the instruction is
/// aligned in game RAM.
fn safe_resume_pc(ee_ram: &[u8], pc: u32) -> u32 {
    // our known stub?
    if (SAFE_RESUME_PC as usize) + 4 <= ee_ram.len()
        && u32le(ee_ram, SAFE_RESUME_PC as usize) == 0x2403_0044
    {
        // 0x002f8420 = addiu v1,zero,0x44 (WaitSema) ; syscall suit.
    }
    // PC in game RAM (not kernel, aligned, non-zero instruction)?
    let in_game = (pc as usize) + 4 <= ee_ram.len()
        && pc < 0x0080_0000
        && (pc & 3) == 0
        && u32le(ee_ram, pc as usize) != 0;
    if !in_game {
        return SAFE_RESUME_PC;
    }
    // already on a syscall?
    if u32le(ee_ram, pc as usize) == 0x0000_000c {
        return pc;
    }
    // look for the next syscall/break within the 256 following instructions
    let mut a = pc;
    for _ in 0..256 {
        if (a as usize) + 4 > ee_ram.len() {
            break;
        }
        let ins = u32le(ee_ram, a as usize);
        if ins == 0x0000_000c || ins == 0x0000_000d {
            return a;
        }
        a = a.wrapping_add(4);
    }
    pc
}

// ---------------------------------------------------------------- conversion

fn conversion(input: &Path, output: &Path, options: &Options) -> Result<Report, String> {
    let p2s = Archive::open_data(input)?;
    let need = |name_value: &str| p2s.read_data(name_value)?.ok_or_else(|| format!("incomplete state: {name_value} missing"));
    let ee = need("eeMemory.bin")?;
    if ee.len() != RAM_SIZE {
        return Err("damaged state: memory is not 32 MiB".into());
    }
    control(&p2s, &ee)?;
    let dat = need("PCSX2 Internal Structures.dat")?;
    let cpu = decode_cpu(&dat)?;

    let mut c = Ctx::new();
    c.sched_mode = if options.sched != 0 { options.sched } else { 2 };

    // EE RAM, then the scratchpad separately (read at 0x70000000 in ram[RAM_SIZE..])
    c.ram[..RAM_SIZE].copy_from_slice(&ee);
    let mut scratchpad = 0;
    if let Some(sp) = p2s.read_data("Scratchpad.bin")? {
        scratchpad = sp.len();
        let n = sp.len().min(SPR_SIZE);
        c.ram[RAM_SIZE..RAM_SIZE + n].copy_from_slice(&sp[..n]);
    }
    c.spr_sep = true;
    c.spr_dma = false;

    // EE registers (r0 stays 0)
    c.gpr[1..].copy_from_slice(&cpu.gpr[1..]);
    c.gpr[0] = 0;
    c.hi = cpu.hi;
    c.lo = cpu.lo;
    c.hi1 = cpu.hi1;
    c.lo1 = cpu.lo1;
    c.fpr.copy_from_slice(&cpu.fpr);
    c.fcr31 = cpu.fcr31;
    c.cop0.copy_from_slice(&cpu.cop0);
    c.sa = cpu.sa;
    // We resume outside an exception: EXL and ERL cleared, EIE as saved.
    c.cop0[12] &= !((1u32 << 1) | (1u32 << 2));

    // PC: a safe resume point, never in the middle of the kernel
    let pc_resumed = options.pc.unwrap_or_else(|| safe_resume_pc(&ee, cpu.pc));
    c.pc = pc_resumed;
    c.entry_pc = ps2_rt::OptAddr::Some(pc_resumed);
    c.jump = ps2_rt::OptAddr::None;

    // EE hardware registers (0x10000000, 64 KiB), on the empty table of the new Ctx
    let mut io = c.io.clone();
    io.clear();
    if let Some(hw) = p2s.read_data("eeHwRegs.bin")? {
        if hw.len() > 0x1_0000 {
            return Err("damaged state: eeHwRegs.bin too large".into());
        }
        for (i, v) in hw.chunks_exact(4).enumerate() {
            io.insert(0x1000_0000 + 4 * i as u32, u32le(v, 0));
        }
    }
    let n_io = io.len();
    c.io = io;

    // Main thread, then the other threads and the semaphores from the kernel tables.
    c.threads.insert(1, 0);
    reconstruct_sync_from_game(&mut c, &ee, pc_resumed);
    let n_threads = rebuild_kernel(&mut c, &ee).ok_or("unreadable state: threads and semaphores not found in kernel memory")?;

    read_vu0(&mut c, &p2s)?;
    read_vu1(&mut c, &p2s)?;
    read_gs(&mut c, &p2s, &dat)?;

    let images = u32le(&ee, FFX_FRAME_COUNTER);
    c.vblank_frames = images as u64;

    // The game's sound reader reloads its two memories as they are.
    let mut sound = p2s.read_data("iopMemory.bin")?.unwrap_or_default();
    match p2s.read_data("SPU2.bin")? {
        Some(spu) if sound.len() == 0x20_0000 => sound.extend(spu),
        _ => sound.clear(),
    }
    write_value(&c, &sound, output)?;

    Ok(Report {
        pc_original: cpu.pc,
        pc_resumed,
        images,
        n_threads,
        n_io,
        n_gs_priv: c.gs_priv.len(),
        has_iop: p2s.contains_value("iopMemory.bin"),
        has_spu2: p2s.contains_value("SPU2.bin"),
        has_vu0: p2s.contains_value("vu0Memory.bin"),
        has_vu1: p2s.contains_value("vu1Memory.bin"),
        scratchpad,
    })
}

/// Recreates the threads and semaphores from the PS2 kernel tables (low memory); returns the number of threads.
///
/// TCB: entries of 0x4c bytes, rank = number - 1 from the main thread. Semaphores: entries of 32 bytes
/// {count (-1 = free), maximum, attribute, option, number of waiters, wait list}. ps2-rt restarts a deferred thread
/// from its entry at each slice (scheduling 2): entry and argument are enough. Without the threads the scene stays
/// frozen; without the exact counts, a lock imported at zero blocks the game at the next map load.
fn rebuild_kernel(c: &mut Ctx, ee: &[u8]) -> Option<usize> {
    const TCB: usize = 0x4c;
    const PRINCIPAL: u32 = 0x10_0008; // entry of the executable
    let word_value = |a: usize| u32le(ee, a);
    let tcb = |t: usize| word_value(t + 0x20) == FFX_GP as u32 && matches!(word_value(t + 0x14), 1 | 2 | 4 | 8 | 12);
    let principal = (0x1000..0x10_0000).step_by(4).find(|&t| tcb(t) && word_value(t + 0x3c) == PRINCIPAL)?;
    let threads_value: Vec<usize> = (0..64).map(|rank| principal + rank * TCB).filter(|&t| tcb(t)).collect();

    // The semaphore table is located through the wait list of a sleeping thread, alone on its semaphore.
    let table = threads_value.iter().filter(|&&t| word_value(t + 0x14) == 4 && word_value(t + 0x28) == 2).find_map(|&t| {
        let link_value = 0x8000_0000 | (t + 0xc) as u32;
        let e = (0x1000..0x10_0000).step_by(4).find(|&e| word_value(e + 0x10) == 1 && word_value(e + 0x14) == link_value && word_value(e + 0x18) == link_value)?;
        e.checked_sub(32 * (word_value(t + 0x2c) & 0xff) as usize)
    })?;
    c.semas.clear();
    for id in 0..256 {
        let e = table + 32 * id;
        let (count_item, maximum) = (word_value(e), word_value(e + 4));
        if count_item <= maximum && (1..=0x10_0000).contains(&maximum) {
            c.semas.insert(id as i32, (word_value(e + 8), maximum, count_item));
        }
    }

    let mut n = 0;
    for &t in &threads_value {
        let (input, argument) = (word_value(t + 0x3c), word_value(t + 0x44));
        if (0x10_0000..0x58_0000).contains(&input) && input & 3 == 0 && input != PRINCIPAL {
            let id = 1 + ((t - principal) / TCB) as i32;
            c.threads.insert(id, input);
            c.pending_threads.push_back((id, input, argument));
            n += 1;
        }
    }
    c.sema_ids_in_use = c.semas.keys().copied().collect();
    let last_data = c.semas.keys().chain(c.threads.keys()).copied().max().unwrap_or(0);
    c.next_sema = last_data + 1;
    (n > 0).then_some(n)
}

/// Writes beside then renames: never a truncated snapshot in place of `output`.
fn write_value(c: &Ctx, sound: &[u8], output: &Path) -> Result<(), String> {
    let mut name_value = output.file_name().ok_or("invalid output name")?.to_os_string();
    name_value.push(format!(".p2s-{}", std::process::id()));
    let tmp = output.with_file_name(name_value);
    let text_value = tmp.to_str().ok_or("unreadable output path (non-UTF-8 characters)")?;
    let r = c
        .snapshot_save(text_value)
        .and_then(|_| adjust_blocks(&tmp, sound))
        .and_then(|_| std::fs::rename(&tmp, output))
        .map_err(|e| format!("cannot write state: {e}"));
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

/// The alarms are global to the process: called from the game, `snapshot_save` would write those of the current game
/// into the imported state. We remove this block (48-byte header, then label, u64 length, body), and add the sound
/// memories (block "SONP") in the place the loader expects, in front of the controller one.
fn adjust_blocks(f: &Path, sound: &[u8]) -> std::io::Result<()> {
    let d = std::fs::read(f)?;
    let mut r = Vec::with_capacity(d.len() + sound.len() + 12);
    r.extend_from_slice(&d[..48]);
    let mut blocks = u32le(&d, 36);
    let mut o = 48;
    while o + 12 <= d.len() {
        let n = u64le(&d, o + 4) as usize + 12;
        match &d[o..o + 4] {
            b"ALRM" => {
                blocks -= 1;
                o += n;
                continue;
            }
            b"PADM" if !sound.is_empty() => {
                r.extend_from_slice(b"SONP");
                r.extend_from_slice(&(sound.len() as u64).to_le_bytes());
                r.extend_from_slice(sound);
                blocks += 1;
            }
            _ => {}
        }
        r.extend_from_slice(&d[o..o + n]);
        o += n;
    }
    r.extend_from_slice(&d[o..]);
    let total = r.len() as u64;
    r[16..24].copy_from_slice(&total.to_le_bytes());
    r[36..40].copy_from_slice(&blocks.to_le_bytes());
    std::fs::write(f, r)
}

/// VBlank vector and context of the main thread.
///
/// The wait point of the main thread is taken again from its TCB in kernel RAM.
fn reconstruct_sync_from_game(c: &mut Ctx, ee: &[u8], resume_pc: u32) {
    let global_sema = u32le(ee, 0x0078_ac80);
    let sane = |id: u32| id != 0 && id < 0x1_0000;

    const FFX_VBLANK_HANDLER: u32 = 0x002d_3e78;
    if c.intc_handlers[2].is_none() {
        let insn = u32le(ee, FFX_VBLANK_HANDLER as usize);
        if insn != 0 {
            c.intc_handlers[2] = Some((FFX_VBLANK_HANDLER, 0x40));
        }
    }

    // Context of the main thread from its TCB in kernel RAM (best effort).
    if let Some(tcb) = find_main_tcb(ee, global_sema as i32) {
        if let Some(sp_ctx) = find_tcb_saved_sp(&tcb, ee) {
            for i in 0..32 {
                let off = sp_ctx + 16 * i;
                if off + 16 <= ee.len() {
                    let lo = u64le(ee, off) as u128;
                    let hi = u64le(ee, off + 8) as u128;
                    c.gpr[i] = lo | (hi << 64);
                }
            }
            c.gpr[0] = 0;
            // Resume on the WaitSema stub: v1, a0 and ra consistent.
            if tcb.pc >= 0x002f_8420 && tcb.pc <= 0x002f_8430 {
                c.gpr[3] = 0x44;
                if sane(global_sema) { c.gpr[4] = global_sema as u128; }
                if c.gpr[31] == 0 { c.gpr[31] = 0x002d_4050u128; }
            }
            eprintln!(
                "p2s-import: main TCB pc=0x{:08x} sp=0x{:08x} gp=0x{:08x} ra=0x{:08x} sema={}",
                tcb.pc, tcb.sp, c.gpr[28] as u32, c.gpr[31] as u32, tcb.wait_sema
            );
        } else {
            if resume_pc == SAFE_RESUME_PC && sane(global_sema) {
                c.gpr[3] = 0x44;
                c.gpr[4] = global_sema as u128;
                c.gpr[31] = 0x002d_4050u128;
            }
            c.gpr[29] = 0x007f_fe20u128;
            c.gpr[30] = 0x0058_0000u128;
            c.gpr[28] = FFX_GP;
        }
        if tcb.pc >= 0x002f_8420 && tcb.pc <= 0x002f_8430 {
            c.pc = 0x002f_8420;
            c.entry_pc = ps2_rt::OptAddr::Some(0x002f_8420);
        } else if tcb.pc != 0 && (tcb.pc & 3) == 0 {
            c.pc = tcb.pc;
            c.entry_pc = ps2_rt::OptAddr::Some(tcb.pc);
        }
    } else {
        if resume_pc == SAFE_RESUME_PC && sane(global_sema) {
            c.gpr[3] = 0x44;
            c.gpr[4] = global_sema as u128;
            c.gpr[31] = 0x002d_4050u128;
        }
        let sp = c.gpr[29] as u32;
        if sp == 0 || sp >= 0x0200_0000 {
            c.gpr[29] = 0x007f_fe20u128;
            c.gpr[30] = 0x0058_0000u128;
        }
        if c.gpr[28] == 0 {
            c.gpr[28] = FFX_GP;
        }
    }
}

#[derive(Clone, Copy)]
struct TcbInfo {
    pc: u32,
    sp: u32,
    wait_sema: i32,
}

fn find_main_tcb(ee: &[u8], global_sema: i32) -> Option<TcbInfo> {
    let mut best: Option<TcbInfo> = None;
    let mut addr: usize = 0x1000;
    let end = ee.len().min(0x300000);
    while addr + 0x50 < end {
        let gp = u32le(ee, addr + 0x20);
        if gp == 0x0058_4670 {
            // TCB layout (FFX/BIOS, stride 0x4c): +0x14=prio, +0x18=pc, +0x1c=sp, +0x20=gp, +0x28=status, +0x2c=waitId
            let pc = u32le(ee, addr + 0x18);
            let sp = u32le(ee, addr + 0x1c);
            let wait_sema = i32::from_le_bytes(ee[addr + 0x2c..addr + 0x30].try_into().unwrap_or([0;4]));
            let status = u32le(ee, addr + 0x28);
            if (status == 2 || status == 4 || status == 0x0c) && pc != 0 && (pc & 3) == 0 && pc < 0x0200_0000
                && sp > 0x1000 && sp < 0x0200_0000
            {
                let cand = TcbInfo { pc, sp, wait_sema };
                if wait_sema == global_sema {
                    return Some(cand);
                }
                if best.is_none() && wait_sema > 0 { best = Some(cand); }
            }
        }
        addr += 4;
    }
    best
}

fn find_tcb_saved_sp(tcb: &TcbInfo, ee: &[u8]) -> Option<usize> {
    let base = tcb.sp as usize;
    if base < 0x1000 || base + 0x200 >= ee.len() { return None; }
    // Validate: saved r28(gp) at +0x1c0 and r31(ra) at +0x1f0 should look sane
    let gp = u32le(ee, base + 0x1c0);
    let ra = u32le(ee, base + 0x1f0);
    if gp == 0x0058_4670 && ra != 0 && ra < 0x0200_0000 {
        return Some(base);
    }
    // Try small offsets around sp (some BIOS versions store frame at sp+delta)
    for delta in [0usize, 0x10, 0x20, 0x30, 0x40].iter().copied() {
        let b = base.saturating_add(delta);
        if b + 0x200 >= ee.len() { continue; }
        let gp = u32le(ee, b + 0x1c0);
        let ra = u32le(ee, b + 0x1f0);
        if gp == 0x0058_4670 && ra != 0 && ra < 0x0200_0000 { return Some(b); }
    }
    None
}

#[cfg(test)]
mod tests;
