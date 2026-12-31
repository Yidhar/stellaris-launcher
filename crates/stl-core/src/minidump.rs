//! Reading the minidump the game writes when it crashes: which module the crash was in, and a small copy of the dump that keeps what a
//! debugger needs (threads, registers, stacks, modules) and leaves out the rest of the memory (the environment, the heap, the game's data).

/// A range of memory in the dump: its address, size, and where it is in the file.
type Range = (u64, usize, usize);

#[derive(Debug, Clone, PartialEq)]
pub struct Module {
    pub base: u64,
    pub size: u64,
    /// the PE link timestamp
    pub timestamp: u32,
    pub path: String,
}

impl Module {
    pub fn name(&self) -> &str {
        self.path.rsplit(['\\', '/']).next().unwrap_or(&self.path)
    }
}

/// An address by its module.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    /// the index in `Dump::modules`; None for a module that was unloaded before the crash
    pub module: Option<usize>,
    pub name: String,
    pub offset: u64,
}

impl std::fmt::Display for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}+0x{:X}", self.name, self.offset)
    }
}

pub struct Dump<'a> {
    b: &'a [u8],
    streams: Vec<(u32, usize, usize)>,
    pub modules: Vec<Module>,
    pub unloaded: Vec<Module>,
    ranges: Vec<Range>,
    /// the exception's code, its address and the thread it was on
    pub code: u32,
    pub address: u64,
    pub thread: u32,
    /// where the crashed thread's registers are in the file, and their size
    context: (usize, usize),
}

const THREADS: u32 = 3;
const MODULES: u32 = 4;
const MEMORY: u32 = 5;
const EXCEPTION: u32 = 6;
const SYSTEM: u32 = 7;
const MEMORY64: u32 = 9;
const UNLOADED: u32 = 14;
const MISC: u32 = 15;

/// x64 `CONTEXT`: where Rsp and Rip are, and the sixteen integer registers.
const RSP: usize = 0x98;
const RIP: usize = 0xF8;
const REGISTERS: usize = 0x78;

/// How much of a stack is kept: the crashed thread's, and any other's.
const CRASHED_STACK: usize = 256 * 1024;
const OTHER_STACK: usize = 32 * 1024;
/// what is kept below the stack pointer
const RED_ZONE: usize = 128;
/// what is kept around the address in a register, each way
const AROUND: u64 = 512;

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(at..at.checked_add(8)?)?.try_into().ok()?))
}

fn string_at(b: &[u8], at: usize) -> Option<String> {
    let len = u32_at(b, at)? as usize;
    let raw = b.get(at + 4..(at + 4).checked_add(len)?)?;
    Some(String::from_utf16_lossy(&raw.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()))
}

impl<'a> Dump<'a> {
    /// None when it is not a minidump of a 64-bit program's crash, or is cut off.
    pub fn parse(b: &'a [u8]) -> Option<Dump<'a>> {
        if b.get(..4)? != b"MDMP" {
            return None;
        }
        let (count, dir) = (u32_at(b, 8)? as usize, u32_at(b, 12)? as usize);
        let mut streams = Vec::new();
        for i in 0..count.min(256) {
            let at = dir + 12 * i;
            let (kind, size, rva) = (u32_at(b, at)?, u32_at(b, at + 4)? as usize, u32_at(b, at + 8)? as usize);
            if kind != 0 {
                streams.push((kind, size, rva));
            }
        }
        let find = |k: u32| streams.iter().find(|s| s.0 == k).map(|s| s.2);
        let mut modules = Vec::new();
        let at = find(MODULES)?;
        for i in 0..(u32_at(b, at)? as usize).min(4096) {
            let m = at + 4 + 108 * i;
            modules.push(Module { base: u64_at(b, m)?, size: u32_at(b, m + 8)? as u64, timestamp: u32_at(b, m + 16)?, path: string_at(b, u32_at(b, m + 20)? as usize)? });
        }
        let mut unloaded = Vec::new();
        if let Some(at) = find(UNLOADED) {
            let (head, each) = (u32_at(b, at)? as usize, u32_at(b, at + 4)? as usize);
            for i in 0..(u32_at(b, at + 8)? as usize).min(1024) {
                let m = at + head + each * i;
                unloaded.push(Module { base: u64_at(b, m)?, size: u32_at(b, m + 8)? as u64, timestamp: u32_at(b, m + 16)?, path: string_at(b, u32_at(b, m + 20)? as usize)? });
            }
        }
        let mut ranges = Vec::new();
        if let Some(at) = find(MEMORY) {
            for i in 0..(u32_at(b, at)? as usize).min(1 << 20) {
                let r = at + 4 + 16 * i;
                ranges.push((u64_at(b, r)?, u32_at(b, r + 8)? as usize, u32_at(b, r + 12)? as usize));
            }
        }
        if let Some(at) = find(MEMORY64) {
            let mut file = u64_at(b, at + 8)? as usize;
            for i in 0..(u64_at(b, at)? as usize).min(1 << 20) {
                let r = at + 16 + 16 * i;
                let size = u64_at(b, r + 8)? as usize;
                ranges.push((u64_at(b, r)?, size, file));
                file = file.checked_add(size)?;
            }
        }
        // ranges cut off at the end of the file are not used
        ranges.retain(|r| r.2.checked_add(r.1).is_some_and(|e| e <= b.len()));
        let e = find(EXCEPTION)?;
        let context = (u32_at(b, e + 164)? as usize, u32_at(b, e + 160)? as usize);
        // x64 only: a CONTEXT of 0x4D0 bytes (or more, with the extended state)
        if context.1 < 0x4D0 || context.0.checked_add(context.1)? > b.len() {
            return None;
        }
        Some(Dump { b, streams, modules, unloaded, ranges, code: u32_at(b, e + 8)?, address: u64_at(b, e + 24)?, thread: u32_at(b, e)?, context })
    }

    fn stream(&self, kind: u32) -> Option<(usize, usize)> {
        self.streams.iter().find(|s| s.0 == kind).map(|s| (s.1, s.2))
    }

    /// Which module an address is in; an unloaded one when no loaded one has it.
    pub fn place(&self, address: u64) -> Option<Place> {
        let inside = |m: &Module| address >= m.base && address - m.base < m.size;
        if let Some(i) = self.modules.iter().position(inside) {
            let m = &self.modules[i];
            return Some(Place { module: Some(i), name: m.name().to_string(), offset: address - m.base });
        }
        self.unloaded.iter().rev().find(|m| inside(m)).map(|m| Place { module: None, name: m.name().to_string(), offset: address - m.base })
    }

    fn range_of(&self, address: u64) -> Option<Range> {
        self.ranges.iter().copied().find(|r| address >= r.0 && address - r.0 < r.1 as u64)
    }

    /// What on the crashed thread's stack points into a module, from the top: the return addresses, and some leftovers of earlier calls
    /// (nothing here unwinds properly, so it is a hint). At most `max`, one after another in the same place counted once.
    pub fn stack(&self, max: usize) -> Vec<Place> {
        let mut out: Vec<Place> = Vec::new();
        let Some(rsp) = u64_at(self.b, self.context.0 + RSP) else { return out };
        let Some((start, size, file)) = self.range_of(rsp) else { return out };
        let from = (rsp - start) as usize;
        for at in (file + from..file + size).step_by(8).take(4096) {
            let Some(p) = u64_at(self.b, at).and_then(|v| self.place(v)) else { continue };
            // offset 0 is the module's handle, not code
            if p.module.is_some() && p.offset != 0 && out.last() != Some(&p) {
                out.push(p);
                if out.len() == max {
                    break;
                }
            }
        }
        out
    }

    /// The dump again with only the system, the modules, the exception, the threads with their stacks, and a little memory around the
    /// addresses in the crashed thread's registers. None when a part it needs is missing.
    pub fn slim(&self) -> Option<Vec<u8>> {
        let b = self.b;
        let mut w = Writer::default();
        let kinds: Vec<u32> = [SYSTEM, MISC, MODULES, UNLOADED, THREADS, EXCEPTION].into_iter().filter(|k| self.stream(*k).is_some()).chain([MEMORY]).collect();
        w.out.resize(32 + 12 * kinds.len(), 0);
        let mut dir: Vec<(u32, usize, usize)> = Vec::new();
        let mut memory: Vec<Range> = Vec::new();
        let mut crashed = (0usize, 0usize);
        for kind in kinds {
            let (size, rva) = self.stream(kind).unwrap_or_default();
            match kind {
                SYSTEM => {
                    let at = w.copy(b.get(rva..rva + size.min(56))?);
                    let text = w.string(b, u32_at(b, rva + 24)? as usize)?;
                    w.set32(at + 24, text);
                    dir.push((kind, size.min(56), at));
                }
                MISC => {
                    // the process id and times; what follows (power, time zone, build strings) is not needed
                    let at = w.copy(b.get(rva..rva + size.min(24))?);
                    w.set32(at, size.min(24));
                    dir.push((kind, size.min(24), at));
                }
                MODULES => {
                    let n = self.modules.len();
                    let at = w.copy(b.get(rva..rva + 4 + 108 * n)?);
                    w.set32(at, n);
                    for i in 0..n {
                        let (from, to) = (rva + 4 + 108 * i, at + 4 + 108 * i);
                        let name = w.string(b, u32_at(b, from + 20)? as usize)?;
                        w.set32(to + 20, name);
                        // the PDB's name and id, for its symbols; the old-style debug record is dropped
                        let (cv, cv_at) = (u32_at(b, from + 76)? as usize, u32_at(b, from + 80)? as usize);
                        let cv_new = if cv == 0 { 0 } else { w.copy(b.get(cv_at..cv_at.checked_add(cv)?)?) };
                        w.set32(to + 80, cv_new);
                        w.set32(to + 84, 0);
                        w.set32(to + 88, 0);
                    }
                    dir.push((kind, 4 + 108 * n, at));
                }
                UNLOADED => {
                    let (head, each, n) = (u32_at(b, rva)? as usize, u32_at(b, rva + 4)? as usize, self.unloaded.len());
                    let at = w.copy(b.get(rva..rva + head + each * n)?);
                    w.set32(at + 8, n);
                    for i in 0..n {
                        let name = w.string(b, u32_at(b, rva + head + each * i + 20)? as usize)?;
                        w.set32(at + head + each * i + 20, name);
                    }
                    dir.push((kind, head + each * n, at));
                }
                THREADS => {
                    let n = (u32_at(b, rva)? as usize).min(4096);
                    let at = w.copy(b.get(rva..rva + 4 + 48 * n)?);
                    w.set32(at, n);
                    for i in 0..n {
                        let (from, to) = (rva + 4 + 48 * i, at + 4 + 48 * i);
                        let mine = u32_at(b, from)? == self.thread;
                        let (ctx, ctx_at) = (u32_at(b, from + 40)? as usize, u32_at(b, from + 44)? as usize);
                        // from the stack pointer up. A dump with all the memory (the game's) has the stacks only there, and nothing in
                        // the thread's own record
                        let context = if mine { self.context.0 } else { ctx_at };
                        let below = if ctx >= 0x4D0 || mine { u64_at(b, context + RSP) } else { None }.and_then(|rsp| {
                            let (start, size, file) = self.range_of(rsp)?;
                            let skip = ((rsp - start) as usize).saturating_sub(RED_ZONE) & !15;
                            Some((start + skip as u64, size - skip, file + skip))
                        });
                        let (start, size, file) = match below {
                            Some(r) => r,
                            None => (u64_at(b, from + 24)?, u32_at(b, from + 32)? as usize, u32_at(b, from + 36)? as usize),
                        };
                        let keep = size.min(if mine { CRASHED_STACK } else { OTHER_STACK });
                        let stack = if keep == 0 { 0 } else { w.copy(b.get(file..file.checked_add(keep)?)?) };
                        w.out[to + 24..to + 32].copy_from_slice(&start.to_le_bytes());
                        w.set32(to + 32, keep);
                        w.set32(to + 36, stack);
                        if keep > 0 {
                            memory.push((start, keep, stack));
                        }
                        let ctx_new = w.copy(b.get(ctx_at..ctx_at.checked_add(ctx)?)?);
                        w.set32(to + 44, ctx_new);
                    }
                    dir.push((kind, 4 + 48 * n, at));
                }
                EXCEPTION => {
                    let at = w.copy(b.get(rva..rva + 168)?);
                    crashed = (w.copy(&b[self.context.0..self.context.0 + self.context.1]), self.context.1);
                    w.set32(at + 164, crashed.0);
                    dir.push((kind, 168, at));
                }
                _ => {
                    // the code at the crash and what the registers point at
                    let mut wanted: Vec<u64> = (0..16).filter_map(|r| u64_at(b, self.context.0 + REGISTERS + 8 * r)).collect();
                    wanted.extend(u64_at(b, self.context.0 + RIP));
                    for a in wanted {
                        let Some((start, size, file)) = self.range_of(a) else { continue };
                        let (from, to) = (a.saturating_sub(AROUND).max(start), (a + AROUND).min(start + size as u64));
                        // a debugger wants no address twice
                        if memory.iter().any(|m| from < m.0 + m.1 as u64 && m.0 < to) {
                            continue;
                        }
                        let bytes = &b[file + (from - start) as usize..file + (to - start) as usize];
                        let new = w.copy(bytes);
                        memory.push((from, bytes.len(), new));
                    }
                    memory.sort();
                    let mut list = (memory.len() as u32).to_le_bytes().to_vec();
                    for (start, size, file) in &memory {
                        list.extend(start.to_le_bytes());
                        list.extend((*size as u32).to_le_bytes());
                        list.extend((*file as u32).to_le_bytes());
                    }
                    let at = w.copy(&list);
                    dir.push((kind, list.len(), at));
                }
            }
        }
        debug_assert!(crashed.1 > 0);
        // the header: signature, version, the streams, no checksum, the time; the flags say a plain dump
        w.out[..8].copy_from_slice(&b[..8]);
        w.set32(8, dir.len());
        w.set32(12, 32);
        w.out[20..24].copy_from_slice(&b[20..24]);
        for (i, (kind, size, at)) in dir.iter().enumerate() {
            w.set32(32 + 12 * i, *kind as usize);
            w.set32(36 + 12 * i, *size);
            w.set32(40 + 12 * i, *at);
        }
        Some(w.out)
    }
}

#[derive(Default)]
struct Writer {
    out: Vec<u8>,
}

impl Writer {
    /// Appends, aligned to 16 (a CONTEXT wants it); returns where.
    fn copy(&mut self, bytes: &[u8]) -> usize {
        self.out.resize(self.out.len().next_multiple_of(16), 0);
        let at = self.out.len();
        self.out.extend_from_slice(bytes);
        at
    }

    fn string(&mut self, b: &[u8], from: usize) -> Option<usize> {
        let len = u32_at(b, from)? as usize;
        let mut s = b.get(from..from.checked_add(4 + len)?)?.to_vec();
        s.extend([0, 0]);
        Some(self.copy(&s))
    }

    fn set32(&mut self, at: usize, v: usize) {
        self.out[at..at + 4].copy_from_slice(&(v as u32).to_le_bytes());
    }
}
