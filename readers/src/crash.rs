//! Crash, debug and trace artifacts: dumps, symbol databases, event logs
//! and profiles. Each is read from its own structures in bounded pieces —
//! a 30 GB dump costs what its header and tables cost — and nothing a
//! file claims (an offset, a count, a length) is trusted.

use crate::binkit::{
    LIST, Out, Src, be, filetime, flags, group, guid, hex, le, named, num, pick, text as cstr, utf16le,
};
use crate::schema::{Body, Node};
use crate::sig::Hit;
use crate::util;
use std::collections::HashMap;

/// The most rows one table of records holds; its true count stands beside it.
const ROWS: usize = 2000;

const MSF7: &[u8] = b"Microsoft C/C++ MSF 7.00\r\n\x1aDS\0\0\0";
const MSF2: &[u8] = b"Microsoft C/C++ program database 2.00\r\n\x1aJG";

/// By signature: the file's first bytes (up to 1 MB), when no core
/// signature matched.
pub fn magic(head: &[u8]) -> Option<Hit> {
    let at = |off: usize, sig: &[u8]| head.get(off..off + sig.len()) == Some(sig);
    Some(if at(0, b"MDMP") {
        ("minidump", "minidump header")
    } else if at(0, b"PAGEDUMP") || at(0, b"PAGEDU64") {
        ("pagedump", "Windows crash dump header")
    } else if at(0, MSF7) || at(0, MSF2) {
        ("mspdb", "MSF container header")
    } else if at(0, b"JAVA PROFILE 1.0.") {
        ("hprof", "HPROF header")
    } else if at(0, b"ElfFile\0") {
        ("evtx", "Windows event log header")
    } else if at(0, b"\x30\0\0\0LfLe") {
        ("evt", "Windows NT event log header")
    } else if at(0, b"MAM\x04") || (at(4, b"SCCA") && matches!(le(head, 0, 4), Some(17 | 23 | 26 | 30 | 31))) {
        ("prefetch", "Prefetch header")
    } else if at(0, b"LPKSHHRH") {
        ("journal", "systemd journal header")
    } else if at(0, b"PERFILE2") || at(0, b"2ELIFREP") {
        ("perfdata", "perf header")
    } else if gcov_magic(head).is_some() {
        ("gcov", "gcov header")
    } else if llvm_magic(head).is_some() {
        ("llvmprof", "LLVM profile header")
    } else {
        return None;
    })
}

/// A closer look at what the core named `id`: nothing here is a kind of
/// another format.
pub fn refine(_id: &str, _head: &[u8]) -> Option<Hit> {
    None
}

/// A text file with no core lead: an Apple crash report opens with one
/// line of JSON that names its `bug_type`, an older one with `Process:`.
pub fn text(text: &str) -> Option<(Hit, bool)> {
    if ips_header(text).is_some() {
        return Some((("applecrash", "a crash report's header line"), false));
    }
    let head = text.get(..text.len().min(4096)).unwrap_or(text);
    let plain = (head.starts_with("Process:") || head.starts_with("Incident Identifier:"))
        && (text.contains("\nException Type:") || text.contains("\nCrashed Thread:"));
    plain.then_some((("applecrash", "a crash report's first lines"), false))
}

/// The view of a file of format `id`: nothing when the id is not this
/// module's, or the bytes are not what it says.
pub fn read(id: &str, src: &Src, _name: &str) -> Option<Out> {
    match id {
        "minidump" => minidump(src),
        "pagedump" => pagedump(src),
        "mspdb" => pdb(src),
        "hprof" => hprof(src),
        "evtx" => evtx(src),
        "evt" => evt(src),
        "prefetch" => prefetch(src),
        "applecrash" => ips(src),
        "journal" => journal(src),
        "utmp" => utmp(src),
        "perfdata" => perfdata(src),
        "gcov" => gcov(src),
        "llvmprof" => llvmprof(src),
        _ => None,
    }
}

/// A little-endian field that reads zero where the bytes are cut.
fn z(b: &[u8], at: usize, n: usize) -> u64 {
    le(b, at, n).unwrap_or(0)
}

/// Text a file holds, as one line of a table: no control characters.
fn line(b: &[u8]) -> String {
    String::from_utf8_lossy(b).chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().trim().into()
}

/// The last component of a path written with either slash.
fn base(path: &str) -> &str {
    path.rsplit(['\\', '/']).next().unwrap_or(path)
}

// ---- Windows minidump ----

const MD_STREAMS: [(u64, &str); 34] = [
    (0, "unused"),
    (3, "thread list"),
    (4, "module list"),
    (5, "memory list"),
    (6, "exception"),
    (7, "system info"),
    (8, "extended thread list"),
    (9, "memory list (64-bit)"),
    (10, "comment (ANSI)"),
    (11, "comment (Unicode)"),
    (12, "handle data"),
    (13, "function table"),
    (14, "unloaded module list"),
    (15, "misc info"),
    (16, "memory info list"),
    (17, "thread info list"),
    (18, "handle operation list"),
    (19, "token"),
    (20, "JavaScript data"),
    (21, "system memory info"),
    (22, "process VM counters"),
    (23, "IPT trace"),
    (24, "thread names"),
    (0x4767_0001, "Breakpad info"),
    (0x4767_0002, "Breakpad assertion info"),
    (0x4767_0003, "Linux /proc/cpuinfo"),
    (0x4767_0004, "Linux /proc/status"),
    (0x4767_0005, "Linux lsb-release"),
    (0x4767_0006, "Linux command line"),
    (0x4767_0007, "Linux environment"),
    (0x4767_0008, "Linux auxv"),
    (0x4767_0009, "Linux memory maps"),
    (0x4767_000a, "Linux DSO debug"),
    (0x4350_0001, "Crashpad info"),
];

const MD_CPUS: [(u64, &str); 11] = [
    (0, "x86"),
    (1, "MIPS"),
    (3, "PowerPC"),
    (5, "ARM"),
    (6, "Itanium"),
    (9, "x86-64"),
    (12, "ARM64"),
    (0x8001, "SPARC"),
    (0x8002, "PowerPC64"),
    (0x8003, "ARM64"),
    (0x8004, "MIPS64"),
];

const MD_PLATFORMS: [(u64, &str); 9] = [
    (0, "Win32s"),
    (1, "Windows 9x"),
    (2, "Windows"),
    (0x101, "macOS"),
    (0x102, "iOS"),
    (0x201, "Linux"),
    (0x202, "Solaris"),
    (0x203, "Android"),
    (0x206, "Fuchsia"),
];

const NT_EXCEPTIONS: [(u64, &str); 24] = [
    (0x4001_0006, "DBG_PRINTEXCEPTION_C"),
    (0x8000_0002, "DATATYPE_MISALIGNMENT"),
    (0x8000_0003, "BREAKPOINT"),
    (0x8000_0004, "SINGLE_STEP"),
    (0xc000_0005, "ACCESS_VIOLATION"),
    (0xc000_0006, "IN_PAGE_ERROR"),
    (0xc000_0008, "INVALID_HANDLE"),
    (0xc000_0017, "NO_MEMORY"),
    (0xc000_001d, "ILLEGAL_INSTRUCTION"),
    (0xc000_0025, "NONCONTINUABLE_EXCEPTION"),
    (0xc000_008c, "ARRAY_BOUNDS_EXCEEDED"),
    (0xc000_008e, "FLT_DIVIDE_BY_ZERO"),
    (0xc000_0090, "FLT_INVALID_OPERATION"),
    (0xc000_0094, "INTEGER_DIVIDE_BY_ZERO"),
    (0xc000_0095, "INTEGER_OVERFLOW"),
    (0xc000_0096, "PRIVILEGED_INSTRUCTION"),
    (0xc000_00fd, "STACK_OVERFLOW"),
    (0xc000_0135, "DLL_NOT_FOUND"),
    (0xc000_0374, "HEAP_CORRUPTION"),
    (0xc000_0409, "STACK_BUFFER_OVERRUN (fail fast)"),
    (0xc000_0420, "ASSERTION_FAILURE"),
    (0xc000_041d, "FATAL_USER_CALLBACK_EXCEPTION"),
    (0xe043_4352, "CLR exception"),
    (0xe06d_7363, "C++ exception"),
];

const SIGNALS: [(u64, &str); 9] = [
    (4, "SIGILL"),
    (5, "SIGTRAP"),
    (6, "SIGABRT"),
    (7, "SIGBUS"),
    (8, "SIGFPE"),
    (11, "SIGSEGV"),
    (13, "SIGPIPE"),
    (15, "SIGTERM"),
    (31, "SIGSYS"),
];

const MACH_EXCEPTIONS: [(u64, &str); 8] = [
    (1, "EXC_BAD_ACCESS"),
    (2, "EXC_BAD_INSTRUCTION"),
    (3, "EXC_ARITHMETIC"),
    (4, "EXC_EMULATION"),
    (5, "EXC_SOFTWARE"),
    (6, "EXC_BREAKPOINT"),
    (10, "EXC_CRASH"),
    (11, "EXC_RESOURCE"),
];

const MD_FLAGS: [(u64, &str); 19] = [
    (0x1, "data segments"),
    (0x2, "full memory"),
    (0x4, "handle data"),
    (0x8, "filtered memory"),
    (0x10, "scanned memory"),
    (0x20, "unloaded modules"),
    (0x40, "indirectly referenced memory"),
    (0x80, "filtered module paths"),
    (0x100, "process and thread data"),
    (0x200, "private read-write memory"),
    (0x400, "without optional data"),
    (0x800, "full memory info"),
    (0x1000, "thread info"),
    (0x2000, "code segments"),
    (0x4000, "without auxiliary state"),
    (0x8000, "full auxiliary state"),
    (0x1_0000, "private write-copy memory"),
    (0x2_0000, "ignore inaccessible memory"),
    (0x4_0000, "token information"),
];

/// A `MINIDUMP_STRING` at `rva`: its byte length, then UTF-16.
fn md_string(src: &Src, rva: u64) -> String {
    let n = src.at(rva, 4).map_or(0, |b| z(&b, 0, 4)).min(2048);
    utf16le(&src.upto(rva + 4, n as usize))
}

/// One module of a minidump's list.
struct Module {
    path: String,
    base: u64,
    size: u64,
    version: String,
    pdb: String,
}

/// A minidump: its stream directory, the machine and system it was taken
/// on, the exception with the module that holds its address, the modules
/// with their versions, and the threads.
fn minidump(src: &Src) -> Option<Out> {
    let h = src.at(0, 32)?;
    if &h[..4] != b"MDMP" {
        return None;
    }
    let (count, dir_at) = (z(&h, 8, 4), z(&h, 12, 4));
    let mut o = Out::default();
    let dir = src.upto(dir_at, count.min(512) as usize * 12);
    let streams: Vec<(u64, u64, u64)> =
        dir.as_chunks::<12>().0.iter().map(|e| (z(e, 0, 4), z(e, 4, 4), z(e, 8, 4))).collect();
    // A stream's first bytes, as many as a table of it needs.
    let stream = |kind: u64, cap: usize| {
        streams.iter().find(|s| s.0 == kind && s.1 > 0).map(|s| src.upto(s.2, (s.1 as usize).min(cap)))
    };
    o.kv("streams", count.to_string());
    if let Some(t) = crate::binkit::unix_time(z(&h, 20, 4)) {
        o.kv("captured", t);
    }
    let kind = flags(z(&h, 24, 8), &MD_FLAGS);
    o.kv("contents", if kind.is_empty() { "normal (stacks and modules)".into() } else { kind });
    // The machine and the system.
    let mut platform = 2;
    if let Some(s) = stream(7, 56).filter(|s| s.len() >= 28) {
        platform = z(&s, 20, 4);
        o.both("cpu", pick(&MD_CPUS, z(&s, 0, 2), "cpu"));
        if s[6] > 0 {
            o.kv("processors", s[6].to_string());
        }
        let csd = md_string(src, z(&s, 24, 4));
        let mut os =
            format!("{} {}.{}.{}", pick(&MD_PLATFORMS, platform, "platform"), z(&s, 8, 4), z(&s, 12, 4), z(&s, 16, 4));
        if platform >= 0x100 && z(&s, 8, 4) == 0 {
            os = pick(&MD_PLATFORMS, platform, "platform");
        }
        o.lead(os.clone());
        o.kv("system", if csd.is_empty() { os } else { format!("{os} ({csd})") });
    }
    if let Some(s) = stream(15, 24).filter(|s| s.len() >= 24) {
        let known = z(&s, 4, 4);
        if known & 1 != 0 {
            o.kv("process id", z(&s, 8, 4).to_string());
        }
        if let Some(t) = crate::binkit::unix_time(z(&s, 12, 4)).filter(|_| known & 2 != 0) {
            o.kv("process started", t);
        }
    }
    if let Some(s) = stream(0x4767_0006, 2048) {
        let args: Vec<String> = s.split(|c| *c == 0).filter(|a| !a.is_empty()).map(line).collect();
        o.kv("command line", args.join(" "));
    }
    // The modules: each a fixed record, its name and its debug record elsewhere.
    let mut modules = Vec::new();
    let mut module_count = 0;
    if let Some(s) = stream(4, 4 + 108 * ROWS) {
        module_count = z(&s, 0, 4) as usize;
        for m in s.get(4..).unwrap_or_default().as_chunks::<108>().0.iter().take(module_count) {
            // VS_FIXEDFILEINFO, when the module carried one.
            let version = if z(m, 24, 4) == 0xfeef_04bd {
                let (ms, ls) = (z(m, 32, 4), z(m, 36, 4));
                format!("{}.{}.{}.{}", ms >> 16, ms & 0xffff, ls >> 16, ls & 0xffff)
            } else {
                String::new()
            };
            // The CodeView record names the PDB: `RSDS`, a GUID, an age, a path.
            let cv = src.upto(z(m, 80, 4), z(m, 76, 4).min(512) as usize);
            let pdb = if cv.starts_with(b"RSDS") { cstr(cv.get(24..).unwrap_or_default()) } else { String::new() };
            modules.push(Module {
                path: md_string(src, z(m, 20, 4)),
                base: z(m, 0, 8),
                size: z(m, 8, 4),
                version,
                pdb,
            });
        }
    }
    let holder = |addr: u64| modules.iter().find(|m| addr >= m.base && addr - m.base < m.size);
    let mut nodes = Vec::new();
    // The exception: its code by name, where, and in which module.
    let mut crashed = None;
    if let Some(s) = stream(6, 168).filter(|s| s.len() >= 40) {
        let (thread, code, addr) = (z(&s, 0, 4), z(&s, 8, 4), z(&s, 24, 8));
        crashed = Some(thread);
        let name = match platform {
            0x201 | 0x203 => named(&SIGNALS, code),
            0x101 | 0x102 => named(&MACH_EXCEPTIONS, code),
            _ => named(&NT_EXCEPTIONS, code),
        };
        let said = name.map_or(format!("exception 0x{code:x}"), str::to_string);
        nodes.push(Node::new(0, "exception", format!("{said} (0x{code:x})")));
        nodes.push(Node::new(1, "address", format!("0x{addr:x}")));
        nodes.push(Node::new(1, "thread", format!("0x{thread:x}")));
        // An access violation says what it did, and to which address.
        if code == 0xc000_0005 && z(&s, 32, 4) >= 2 {
            let what = pick(&[(0, "read"), (1, "write"), (8, "execute")], z(&s, 40, 8), "access");
            nodes.push(Node::new(1, "access", format!("{what} of 0x{:x}", z(&s, 48, 8))));
        }
        let lead = match holder(addr) {
            Some(m) => {
                nodes.push(Node::new(1, "module", format!("{} + 0x{:x}", base(&m.path), addr - m.base)));
                format!("{said} in {}", base(&m.path))
            }
            None => said,
        };
        o.both("exception", lead);
    }
    group(
        &mut nodes,
        "modules",
        module_count,
        modules.iter().map(|m| {
            let mut v = vec![format!("0x{:x}", m.base), util::size(m.size)];
            v.extend((!m.version.is_empty()).then(|| format!("version {}", m.version)));
            v.extend((!m.pdb.is_empty()).then(|| format!("pdb {}", m.pdb)));
            v.push(m.path.clone());
            (base(&m.path).to_string(), v.join(" · "))
        }),
    );
    // The threads, with the names the dump kept for them.
    let names: HashMap<u64, String> = stream(24, 4 + 12 * ROWS)
        .map(|s| {
            let entries = s.get(4..).unwrap_or_default().as_chunks::<12>().0.iter();
            entries.map(|e| (z(e, 0, 4), md_string(src, z(e, 4, 8)))).collect()
        })
        .unwrap_or_default();
    if let Some(s) = stream(3, 4 + 48 * ROWS) {
        let count = z(&s, 0, 4) as usize;
        o.kv("threads", count.to_string());
        let rows = s.get(4..).unwrap_or_default().as_chunks::<48>().0.iter().take(count).map(|t| {
            let id = z(t, 0, 4);
            let mut v = vec![format!("stack {} at 0x{:x}", util::size(z(t, 32, 4)), z(t, 24, 8))];
            v.extend(names.get(&id).filter(|n| !n.is_empty()).cloned());
            v.extend((crashed == Some(id)).then(|| "crashed".to_string()));
            (format!("thread 0x{id:x}"), v.join(" · "))
        });
        group(&mut nodes, "threads", count, rows.collect::<Vec<_>>());
    }
    let rows = streams
        .iter()
        .map(|(kind, size, rva)| (pick(&MD_STREAMS, *kind, "stream"), format!("{} at 0x{rva:x}", util::size(*size))));
    group(&mut nodes, "streams", count as usize, rows.collect::<Vec<_>>());
    o.tree(nodes);
    Some(o)
}

// ---- Windows kernel crash dump ----

const BUGCHECKS: [(u64, &str); 40] = [
    (0x0a, "IRQL_NOT_LESS_OR_EQUAL"),
    (0x18, "REFERENCE_BY_POINTER"),
    (0x19, "BAD_POOL_HEADER"),
    (0x1a, "MEMORY_MANAGEMENT"),
    (0x1e, "KMODE_EXCEPTION_NOT_HANDLED"),
    (0x24, "NTFS_FILE_SYSTEM"),
    (0x3b, "SYSTEM_SERVICE_EXCEPTION"),
    (0x44, "MULTIPLE_IRP_COMPLETE_REQUESTS"),
    (0x4e, "PFN_LIST_CORRUPT"),
    (0x50, "PAGE_FAULT_IN_NONPAGED_AREA"),
    (0x51, "REGISTRY_ERROR"),
    (0x7a, "KERNEL_DATA_INPAGE_ERROR"),
    (0x7b, "INACCESSIBLE_BOOT_DEVICE"),
    (0x7e, "SYSTEM_THREAD_EXCEPTION_NOT_HANDLED"),
    (0x7f, "UNEXPECTED_KERNEL_MODE_TRAP"),
    (0x8e, "KERNEL_MODE_EXCEPTION_NOT_HANDLED"),
    (0x9f, "DRIVER_POWER_STATE_FAILURE"),
    (0xa0, "INTERNAL_POWER_ERROR"),
    (0xbe, "ATTEMPTED_WRITE_TO_READONLY_MEMORY"),
    (0xc2, "BAD_POOL_CALLER"),
    (0xc4, "DRIVER_VERIFIER_DETECTED_VIOLATION"),
    (0xc5, "DRIVER_CORRUPTED_EXPOOL"),
    (0xd1, "DRIVER_IRQL_NOT_LESS_OR_EQUAL"),
    (0xe2, "MANUALLY_INITIATED_CRASH"),
    (0xef, "CRITICAL_PROCESS_DIED"),
    (0xf4, "CRITICAL_OBJECT_TERMINATION"),
    (0xfc, "ATTEMPTED_EXECUTE_OF_NOEXECUTE_MEMORY"),
    (0x101, "CLOCK_WATCHDOG_TIMEOUT"),
    (0x109, "CRITICAL_STRUCTURE_CORRUPTION"),
    (0x116, "VIDEO_TDR_FAILURE"),
    (0x119, "VIDEO_SCHEDULER_INTERNAL_ERROR"),
    (0x124, "WHEA_UNCORRECTABLE_ERROR"),
    (0x133, "DPC_WATCHDOG_VIOLATION"),
    (0x139, "KERNEL_SECURITY_CHECK_FAILURE"),
    (0x13a, "KERNEL_MODE_HEAP_CORRUPTION"),
    (0x154, "UNEXPECTED_STORE_EXCEPTION"),
    (0x1ca, "SYNTHETIC_WATCHDOG_TIMEOUT"),
    (0x1000_007e, "SYSTEM_THREAD_EXCEPTION_NOT_HANDLED_M"),
    (0x1000_008e, "KERNEL_MODE_EXCEPTION_NOT_HANDLED_M"),
    (0x1000_00d1, "DRIVER_IRQL_NOT_LESS_OR_EQUAL_M"),
];

const MACHINES: [(u64, &str); 6] = [
    (0x14c, "x86"),
    (0x8664, "x86-64"),
    (0x1c0, "ARM"),
    (0x1c4, "ARM (Thumb-2)"),
    (0xaa64, "ARM64"),
    (0x200, "Itanium"),
];

const DUMP_TYPES: [(u64, &str); 6] = [
    (1, "complete memory dump"),
    (2, "kernel memory dump"),
    (4, "small memory dump (triage)"),
    (5, "complete memory dump (bitmap)"),
    (6, "kernel memory dump (bitmap)"),
    (7, "automatic memory dump"),
];

/// A kernel crash dump's header page: the bug check by name with its four
/// parameters, the system it stopped, and the physical memory it holds.
fn pagedump(src: &Src) -> Option<Out> {
    let h = src.upto(0, 0x2000);
    let wide = match h.get(..8)? {
        b"PAGEDUMP" => false,
        b"PAGEDU64" => true,
        _ => return None,
    };
    let mut o = Out::default();
    // The same fields in both widths, at their own offsets: machine,
    // bug check, its parameters and their width, the memory runs, the
    // dump type, the system time.
    let (machine, code, params, word, runs, kind, time) =
        if wide { (0x30, 0x38, 0x40, 8, 0x88, 0xf98, 0xfa8) } else { (0x20, 0x28, 0x2c, 4, 0x64, 0xf88, 0xfc0) };
    o.both("machine", pick(&MACHINES, z(&h, machine, 4), "machine"));
    o.kv("pointers", if wide { "64-bit" } else { "32-bit" });
    let build = match z(&h, 8, 4) {
        0xf => "free build",
        0xc => "checked build",
        _ => "build",
    };
    o.both("system", format!("Windows NT build {} ({build})", z(&h, 12, 4)));
    o.kv("processors", z(&h, machine + 4, 4).to_string());
    let bug = z(&h, code, 4);
    let said = named(&BUGCHECKS, bug).map_or(format!("bug check 0x{bug:x}"), |n| format!("{n} (0x{bug:x})"));
    o.both("bug check", said.clone());
    if let Some(t) = pick_type(z(&h, kind, 4)) {
        o.kv("dump type", t);
    }
    if let Some(t) = filetime(z(&h, time, 8)) {
        o.kv("system time", t);
    }
    let mut nodes = vec![Node::new(0, "bug check", said)];
    for i in 0..4 {
        nodes.push(Node::new(1, format!("parameter {}", i + 1), format!("0x{:x}", z(&h, params + i * word, word))));
    }
    // The physical memory descriptor: a count of runs, then base page and
    // page count of each. A bitmap dump leaves filler there instead.
    let (count, at) = (z(&h, runs, 4) as usize, runs + 2 * word);
    if (1..=64).contains(&count) {
        let run = |i: usize| (z(&h, at + i * 2 * word, word), z(&h, at + i * 2 * word + word, word));
        let pages: u64 = (0..count).map(|i| run(i).1).fold(0, u64::saturating_add);
        o.kv("physical memory", util::size(pages.saturating_mul(4096)));
        let rows = (0..count).map(|i| {
            let (page, n) = run(i);
            (format!("0x{:x}", page.saturating_mul(4096)), util::size(n.saturating_mul(4096)))
        });
        group(&mut nodes, "physical memory runs", count, rows.collect::<Vec<_>>());
    }
    o.tree(nodes);
    Some(o)
}

fn pick_type(k: u64) -> Option<String> {
    named(&DUMP_TYPES, k).map(str::to_string)
}

// ---- Microsoft program database ----

const PDB_STREAMS: [&str; 5] = ["old directory", "PDB info", "TPI (types)", "DBI (modules and sections)", "IPI (ids)"];

const PDB_VERSIONS: [(u64, &str); 6] = [
    (19_941_610, "VC 2"),
    (19_950_623, "VC 4"),
    (19_961_031, "VC 5"),
    (19_990_604, "VC 6"),
    (20_000_404, "VC 7"),
    (20_140_508, "VC 14"),
];

/// A PDB: the MSF container's pages and streams, the info stream's GUID
/// and age (what a symbol server is asked for), the machine the DBI
/// stream names, and every stream with its size.
fn pdb(src: &Src) -> Option<Out> {
    let h = src.at(0, 56)?;
    let mut o = Out::default();
    if h.starts_with(MSF2) {
        o.both("container", "MSF 2.00 (Visual C++ 6 and older)");
        o.kv("page size", util::size(z(&h, 44, 4)));
        o.kv("pages", z(&h, 50, 2).to_string());
        return Some(o);
    }
    if !h.starts_with(MSF7) {
        return None;
    }
    let (bs, pages, dir_bytes, map_at) = (z(&h, 32, 4), z(&h, 40, 4), z(&h, 44, 4), z(&h, 52, 4));
    if !bs.is_power_of_two() || !(512..=65536).contains(&bs) {
        return None;
    }
    o.kv("container", "MSF 7.00");
    o.kv("page size", util::size(bs));
    o.kv("pages", format!("{pages} ({})", util::size(pages * bs)));
    // The stream directory lies in pages the block map lists; a huge one
    // is read as far as its head.
    let want = dir_bytes.min(8 << 20) as usize;
    let ids = src.upto(map_at * bs, want.div_ceil(bs as usize) * 4);
    let mut dir = Vec::with_capacity(want);
    for id in ids.as_chunks::<4>().0 {
        let Some(page) = src.at(z(id, 0, 4) * bs, bs as usize) else { break };
        dir.extend_from_slice(&page);
    }
    dir.truncate(want);
    let count = le(&dir, 0, 4)? as usize;
    o.both("streams", util::counted(count, "stream", "streams"));
    // A stream's size (the nil stream's is all ones), and its first bytes
    // through its own page list, which follows every stream's before it.
    let size = |i: usize| le(&dir, 4 + 4 * i, 4).filter(|s| *s != 0xffff_ffff).unwrap_or(0);
    let stream = |k: usize, max: u64| -> Option<Vec<u8>> {
        let before: u64 = (0..k).map(|i| size(i).div_ceil(bs)).sum();
        let at =
            4usize.checked_add(count.checked_mul(4)?)?.checked_add(usize::try_from(before).ok()?.checked_mul(4)?)?;
        let len = size(k).min(max);
        let mut out = Vec::new();
        for i in 0..len.div_ceil(bs) as usize {
            out.extend_from_slice(&src.at(le(&dir, at + 4 * i, 4)? * bs, bs as usize)?);
        }
        out.truncate(len as usize);
        Some(out)
    };
    let mut names: HashMap<usize, String> = HashMap::new();
    if let Some(info) = stream(1, 64 << 10).filter(|_| count > 1 && count <= 1 << 16) {
        let version = z(&info, 0, 4);
        o.kv("version", pick(&PDB_VERSIONS, version, "version"));
        if let Some(t) = crate::binkit::unix_time(z(&info, 4, 4)) {
            o.kv("signature time", t);
        }
        let age = z(&info, 8, 4);
        o.kv("age", age.to_string());
        if let Some(g) = info.get(12..28).and_then(guid).filter(|_| version >= 20_000_404) {
            // What a symbol server's path holds: the GUID's digits, then the age.
            o.kv("guid", g.clone());
            o.kv("symbol server id", format!("{}{age:X}", g.replace('-', "").to_ascii_uppercase()));
            // The named streams: a string buffer, then a hash table of
            // (offset into it, stream index).
            let mut named = || -> Option<()> {
                let len = le(&info, 28, 4)? as usize;
                let strings = info.get(32..32usize.checked_add(len)?)?;
                let mut at = 32 + len;
                let pairs = le(&info, at, 4)? as usize;
                at += 8;
                for _ in 0..2 {
                    at = at.checked_add(4 + 4 * (le(&info, at, 4)? as usize).min(1 << 16))?;
                }
                for i in 0..pairs.min(256) {
                    let (key, value) = (le(&info, at + 8 * i, 4)?, le(&info, at + 8 * i + 4, 4)?);
                    names.insert(value as usize, crate::binkit::strz(strings, key as usize));
                }
                Some(())
            };
            let _ = named();
        }
    }
    if let Some(dbi) = stream(3, 64).filter(|d| count > 3 && d.len() >= 64) {
        let machine = z(&dbi, 62, 2);
        if let Some(m) = named(&MACHINES, machine) {
            o.lead(m);
            o.kv("machine", m);
        }
        let build = z(&dbi, 14, 2);
        o.kv("built by", format!("toolchain {}.{}", build >> 8 & 0x7f, build & 0xff));
        let f = flags(z(&dbi, 60, 2) & 3, &[(1, "incrementally linked"), (2, "private symbols stripped")]);
        if !f.is_empty() {
            o.kv("flags", f);
        }
    }
    if let Some(a) = o.get("age").map(str::to_string) {
        o.lead(format!("age {a}"));
    }
    let rows = (0..count.min(ROWS)).map(|i| {
        let name = names.get(&i).cloned().or_else(|| PDB_STREAMS.get(i).map(|s| s.to_string())).unwrap_or_default();
        let nil = le(&dir, 4 + 4 * i, 4) == Some(0xffff_ffff);
        vec![i.to_string(), name, if nil { "none".into() } else { util::size(size(i)) }]
    });
    o.table(&["stream", "name", "size"], rows.collect(), count);
    Some(o)
}

// ---- Java heap dump ----

const HPROF_TAGS: [(u64, &str); 14] = [
    (0x01, "UTF8 (string)"),
    (0x02, "LOAD_CLASS"),
    (0x03, "UNLOAD_CLASS"),
    (0x04, "FRAME (stack frame)"),
    (0x05, "TRACE (stack trace)"),
    (0x06, "ALLOC_SITES"),
    (0x07, "HEAP_SUMMARY"),
    (0x0a, "START_THREAD"),
    (0x0b, "END_THREAD"),
    (0x0c, "HEAP_DUMP"),
    (0x0d, "CPU_SAMPLES"),
    (0x0e, "CONTROL_SETTINGS"),
    (0x1c, "HEAP_DUMP_SEGMENT"),
    (0x2c, "HEAP_DUMP_END"),
];

/// An HPROF dump: its version, identifier size and time, then its
/// records counted by tag — every one in the head, and past it as far as
/// a bounded walk gets (heap segments are few and long) — and the first
/// classes it loaded, by name.
fn hprof(src: &Src) -> Option<Out> {
    let head = src.head();
    let end = head.iter().take(32).position(|c| *c == 0)?;
    let version = std::str::from_utf8(&head[..end]).ok()?.strip_prefix("JAVA PROFILE ")?;
    let mut o = Out::default();
    o.both("version", format!("HPROF {version}"));
    let ids = be(head, end + 1, 4)? as usize;
    if !matches!(ids, 4 | 8) {
        return Some(o);
    }
    o.kv("identifier size", format!("{ids} bytes"));
    if let Some(t) = crate::binkit::unix_time(be(head, end + 5, 8)? / 1000) {
        o.kv("written", t);
    }
    // tag → (records, bytes); the strings and classes of the head.
    let mut tags: Vec<(u64, u64, u64)> = Vec::new();
    let (mut strings, mut classes): (HashMap<u64, Vec<u8>>, Vec<u64>) = (HashMap::new(), Vec::new());
    let (mut at, mut loads, mut whole) = ((end + 13) as u64, 0u32, false);
    // The records are walked a megabyte at a time: short ones are read
    // from the piece in hand, a long one (a heap segment) is stepped over.
    let (mut piece_at, mut piece) = (0u64, std::borrow::Cow::Borrowed(head));
    loop {
        if at >= src.size() {
            whole = at == src.size();
            break;
        }
        if at < piece_at || at + 9 > piece_at + piece.len() as u64 {
            loads += 1;
            if loads > 512 {
                break;
            }
            (piece_at, piece) = (at, src.upto(at, 1 << 20));
        }
        let rel = (at - piece_at) as usize;
        let Some(r) = piece.get(rel..rel + 9) else { break };
        let (tag, len) = (u64::from(r[0]), be(r, 5, 4).unwrap_or(0));
        match tags.iter_mut().find(|t| t.0 == tag) {
            Some(t) => (t.1, t.2) = (t.1 + 1, t.2 + len),
            None => tags.push((tag, 1, len)),
        }
        if let Some(body) = piece.get(rel + 9..).and_then(|b| b.get(..len as usize)) {
            match tag {
                1 if body.len() >= ids && body.len() <= ids + 512 && strings.len() < 1 << 18 => {
                    strings.insert(be(body, 0, ids).unwrap_or(0), body[ids..].to_vec());
                }
                2 if classes.len() < LIST => classes.extend(be(body, 8 + ids, ids)),
                _ => {}
            }
        }
        at += 9 + len;
    }
    let records: u64 = tags.iter().map(|t| t.1).sum();
    o.kv(if whole { "records" } else { "records (as far as read)" }, records.to_string());
    let heap: u64 = tags.iter().filter(|t| matches!(t.0, 0x0c | 0x1c)).map(|t| t.2).sum();
    if heap > 0 {
        o.both("heap", format!("{} of heap records", util::size(heap)));
    }
    if !whole {
        o.note(format!("the records of the first {}; the dump goes on", util::size(at.min(src.size()))));
    }
    let mut nodes = Vec::new();
    let loaded = tags.iter().find(|t| t.0 == 2).map_or(0, |t| t.1) as usize;
    tags.sort_by_key(|t| std::cmp::Reverse(t.2));
    let rows = tags.iter().map(|(tag, n, bytes)| {
        (
            pick(&HPROF_TAGS, *tag, "tag"),
            format!("{} · {}", util::counted(*n as usize, "record", "records"), util::size(*bytes)),
        )
    });
    group(&mut nodes, "records by tag", tags.len(), rows.collect::<Vec<_>>());
    let names = classes.iter().filter_map(|id| strings.get(id)).map(|n| (line(n).replace('/', "."), String::new()));
    group(&mut nodes, "loaded classes", loaded, names.collect::<Vec<_>>());
    o.tree(nodes);
    Some(o)
}

// ---- Windows event logs ----

const EVT_LEVELS: [(u64, &str); 6] =
    [(0, "always"), (1, "critical"), (2, "error"), (3, "warning"), (4, "information"), (5, "verbose")];

/// One record's system fields, read from its template's substitution
/// values — only when the values prove themselves: the written time and
/// the record id among them must be the record's own.
fn evtx_event(c: &[u8], at: usize, id: u64, time: u64, providers: &mut HashMap<usize, String>) -> Option<[String; 4]> {
    let mut p = at;
    if c.get(p..p + 4)? == [0x0f, 1, 1, 0] {
        p += 4;
    }
    if *c.get(p)? != 0x0c {
        return None;
    }
    // The template: defined right here the first time, else earlier in
    // the chunk. Either way its definition sits at `def`.
    let def = le(c, p + 6, 4)? as usize;
    p += 10;
    let body = def.checked_add(24)?;
    let size = le(c, def.checked_add(20)?, 4)? as usize;
    if def == p {
        p = body.checked_add(size)?;
    }
    let n = le(c, p, 4)? as usize;
    if !(11..=256).contains(&n) {
        return None;
    }
    // Each value's size and type, then the values in the same order.
    let mut value = p + 4 + 4 * n;
    let mut vals = Vec::with_capacity(11);
    for i in 0..11 {
        let (len, kind) = (le(c, p + 4 + 4 * i, 2)? as usize, *c.get(p + 6 + 4 * i)?);
        vals.push((kind, le(c, value, len.min(8))?));
        value += len;
    }
    if vals[6] != (0x11, time) || vals[10] != (0x0a, id) || vals[3].0 != 6 {
        return None;
    }
    let provider = providers.entry(def).or_insert_with(|| evtx_provider(c.get(body..body + size).unwrap_or_default()));
    Some([
        vals[3].1.to_string(),
        pick(&EVT_LEVELS, vals[0].1, "level"),
        provider.clone(),
        format!("{} / {}", vals[8].1, vals[9].1),
    ])
}

/// The provider a template names: its second literal attribute value,
/// after the events namespace every template opens with.
fn evtx_provider(data: &[u8]) -> String {
    let mut found = Vec::new();
    let mut i = 0;
    while i + 4 <= data.len() && found.len() < 2 {
        let n = z(data, i + 2, 2) as usize;
        let s = data.get(i + 4..i + 4 + 2 * n).filter(|_| data[i] & 0xbf == 0x05 && data[i + 1] == 1 && n > 0);
        let units =
            s.map(|s| s.as_chunks::<2>().0.iter().map(|u| u16::from_le_bytes([u[0], u[1]])).collect::<Vec<_>>());
        match units.and_then(|u| String::from_utf16(&u).ok()).filter(|s| !s.chars().any(char::is_control)) {
            Some(s) => {
                found.push(s);
                i += 4 + 2 * n;
            }
            None => i += 1,
        }
    }
    match found.as_slice() {
        [ns, provider] if ns.starts_with("http://schemas.microsoft.com/win/") => provider.clone(),
        _ => String::new(),
    }
}

/// A Windows event log: the file header, each chunk's range of records,
/// and the first records — id and time always, event id, level, provider
/// and process where the record's values prove themselves.
fn evtx(src: &Src) -> Option<Out> {
    let h = src.at(0, 128)?;
    if !h.starts_with(b"ElfFile\0") {
        return None;
    }
    let mut o = Out::default();
    o.kv("format version", format!("{}.{}", z(&h, 38, 2), z(&h, 36, 2)));
    o.kv("chunks (header)", z(&h, 42, 2).to_string());
    o.kv("next record id", z(&h, 24, 8).to_string());
    let state = flags(z(&h, 120, 4), &[(1, "dirty (not closed cleanly)"), (2, "full")]);
    o.kv("state", if state.is_empty() { "clean".into() } else { state });
    let (mut rows, mut chunks, mut total) = (Vec::new(), 0usize, 0u64);
    let (mut first, mut last, mut times) = (u64::MAX, 0u64, None::<(u64, u64)>);
    let slots = src.size().saturating_sub(4096) / 65536;
    for i in 0..slots.min(4096) {
        let off = 4096 + i * 65536;
        // A chunk is read whole only while the table still has room.
        let c = src.upto(off, if rows.len() < ROWS { 65536 } else { 128 });
        if !c.starts_with(b"ElfChnk\0") {
            continue;
        }
        chunks += 1;
        let (a, b) = (z(&c, 8, 8), z(&c, 16, 8));
        (first, last) = (first.min(z(&c, 24, 8)), last.max(z(&c, 32, 8)));
        total = total.saturating_add(b.saturating_sub(a).saturating_add(1));
        let mut providers = HashMap::new();
        let (mut at, end) = (512usize, (z(&c, 48, 4) as usize).min(c.len()));
        while rows.len() < ROWS && c.get(at..at + 4) == Some(b"\x2a\x2a\0\0") {
            let size = z(&c, at + 4, 4) as usize;
            if size < 28 || at + size > end {
                break;
            }
            let (id, time) = (z(&c, at + 8, 8), z(&c, at + 16, 8));
            times = Some((times.map_or(time, |t| t.0.min(time)), times.map_or(time, |t| t.1.max(time))));
            let mut row = vec![id.to_string(), filetime(time).unwrap_or_default()];
            row.extend(evtx_event(&c, at + 24, id, time, &mut providers).unwrap_or_default());
            rows.push(row);
            at += size;
        }
    }
    o.kv("chunks in use", chunks.to_string());
    o.both("records", util::counted(total as usize, "record", "records"));
    if first <= last {
        o.kv("record ids", format!("{first} to {last}"));
    }
    if let Some((a, b)) = times.and_then(|(a, b)| Some((filetime(a)?, filetime(b)?))) {
        o.kv("first record shown", a);
        o.kv("last record shown", b);
    }
    if slots > 4096 {
        o.note("the first 4096 chunks; the log goes on");
    }
    o.table(&["record", "written", "event id", "level", "provider", "process / thread"], rows, total as usize);
    Some(o)
}

const EVT_TYPES: [(u64, &str); 6] =
    [(0, "success"), (1, "error"), (2, "warning"), (4, "information"), (8, "audit success"), (16, "audit failure")];

/// A Windows NT event log: its header, then each record as it lies —
/// number, time, type, event id, source, computer and its strings.
fn evt(src: &Src) -> Option<Out> {
    let h = src.at(0, 48)?;
    if &h[..8] != b"\x30\0\0\0LfLe" {
        return None;
    }
    let mut o = Out::default();
    o.kv("format version", format!("{}.{}", z(&h, 8, 4), z(&h, 12, 4)));
    let (next, oldest) = (z(&h, 24, 4), z(&h, 28, 4));
    let total = if oldest == 0 { 0 } else { next.saturating_sub(oldest) } as usize;
    o.both("records", util::counted(total, "record", "records"));
    if total > 0 {
        o.kv("record numbers", format!("{oldest} to {}", next - 1));
    }
    o.kv("maximum size", util::size(z(&h, 32, 4)));
    let state = flags(z(&h, 36, 4), &[(1, "dirty"), (2, "wrapped"), (4, "full"), (8, "primary")]);
    if !state.is_empty() {
        o.kv("state", state);
    }
    if z(&h, 40, 4) > 0 {
        o.kv("retention", format!("{} days", z(&h, 40, 4) / 86_400));
    }
    // The records follow the header one after another, each with its own
    // length; the end-of-file record has another shape and ends the walk.
    let (mut rows, mut at) = (Vec::new(), 48u64);
    let mut computer = String::new();
    while rows.len() < ROWS {
        let Some(len) = src.at(at, 8).filter(|r| &r[4..] == b"LfLe").map(|r| z(&r, 0, 4)) else { break };
        let Some(r) = src.at(at, len as usize).filter(|_| (56..=1 << 20).contains(&len)) else { break };
        let source = utf16le(&r[56..]);
        let host = utf16le(r.get(56 + 2 * source.encode_utf16().count() + 2..).unwrap_or_default());
        let mut strings = Vec::new();
        let mut s = z(&r, 36, 4) as usize;
        for _ in 0..z(&r, 26, 2).min(32) {
            let one = utf16le(r.get(s..).unwrap_or_default());
            s += 2 * one.encode_utf16().count() + 2;
            strings.push(one);
        }
        let id = z(&r, 20, 4);
        rows.push(vec![
            z(&r, 8, 4).to_string(),
            crate::binkit::unix_time(z(&r, 12, 4)).unwrap_or_default(),
            pick(&EVT_TYPES, z(&r, 24, 2), "type"),
            (id & 0xffff).to_string(),
            source,
            host.clone(),
            strings.join(" | "),
        ]);
        computer = host;
        at += len;
    }
    if !computer.is_empty() {
        o.kv("computer", computer);
    }
    if let (Some(a), Some(b)) = (rows.first(), rows.last()) {
        o.kv("first record shown", a[1].clone());
        o.kv("last record shown", b[1].clone());
    }
    let total = total.max(rows.len());
    o.table(&["record", "generated", "type", "event id", "source", "computer", "strings"], rows, total);
    Some(o)
}

// ---- Windows Prefetch ----

/// Xpress Huffman (MS-XCA) to exactly `size` bytes, or nothing: every
/// read is checked, a match never reaches before the output's start, and
/// the output never grows past `size`.
fn xpress_huffman(input: &[u8], size: usize) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(size);
    let mut pos = 0usize;
    while out.len() < size {
        // 512 code lengths of 4 bits, then a canonical code of at most 15 bits.
        let table = input.get(pos..pos + 256)?;
        pos += 256;
        let lens: Vec<u8> = table.iter().flat_map(|b| [b & 15, b >> 4]).collect();
        let mut decode = vec![0u16; 1 << 15];
        let mut code = 0usize;
        for bits in 1..=15u8 {
            for (sym, _) in lens.iter().enumerate().filter(|(_, l)| **l == bits) {
                let span = 1usize << (15 - bits);
                decode.get_mut(code..code + span)?.fill(sym as u16);
                code += span;
            }
        }
        let word = |pos: usize| input.get(pos..pos + 2).map(|w| u32::from(u16::from_le_bytes([w[0], w[1]])));
        let mut next = word(pos)? << 16 | word(pos + 2)?;
        pos += 4;
        let mut extra = 16i32;
        let block_end = (out.len() + 65536).min(size);
        while out.len() < block_end {
            let sym = decode[(next >> 17) as usize] as usize;
            let bits = i32::from(lens[sym]);
            if bits == 0 {
                return None;
            }
            next <<= bits;
            extra -= bits;
            if extra < 0 {
                next |= word(pos).unwrap_or(0) << -extra;
                pos += 2;
                extra += 16;
            }
            if sym < 256 {
                out.push(sym as u8);
                continue;
            }
            let (mut len, offset_bits) = ((sym - 256) & 15, ((sym - 256) >> 4) as i32);
            if len == 15 {
                len = usize::from(*input.get(pos)?);
                pos += 1;
                if len == 255 {
                    len = word(pos)? as usize;
                    pos += 2;
                    len = len.checked_sub(15)?;
                }
                len += 15;
            }
            len += 3;
            let offset = (if offset_bits == 0 { 0 } else { next >> (32 - offset_bits) } | 1 << offset_bits) as usize;
            next = next.checked_shl(offset_bits as u32).unwrap_or(0);
            extra -= offset_bits;
            if extra < 0 {
                next |= word(pos).unwrap_or(0) << -extra;
                pos += 2;
                extra += 16;
            }
            let from = out.len().checked_sub(offset)?;
            for i in 0..len.min(size - out.len()) {
                out.push(out[from + i]);
            }
        }
    }
    Some(out)
}

/// A Prefetch file: the program, how often and when it ran, the volumes
/// it ran from, and every file it touched while starting. Windows 10
/// compresses it; that is undone first, within a bound.
fn prefetch(src: &Src) -> Option<Out> {
    let mut o = Out::default();
    let raw = src.upto(0, 8 << 20);
    let unpacked;
    let b: &[u8] = if raw.starts_with(b"MAM\x04") {
        let size = z(&raw, 4, 4);
        o.kv("compression", format!("Xpress Huffman, {} unpacked", util::size(size)));
        let done = (size <= 16 << 20).then(|| xpress_huffman(&raw[8..], size as usize)).flatten();
        match done.filter(|d| d.get(4..8) == Some(b"SCCA")) {
            Some(d) => {
                unpacked = d;
                &unpacked
            }
            None => {
                o.lead("compressed (Windows 10 or later)");
                o.note("its compressed stream could not be unpacked: only its size is known");
                return Some(o);
            }
        }
    } else {
        &raw
    };
    if b.get(4..8)? != b"SCCA" {
        return None;
    }
    let version = le(b, 0, 4)?;
    let system = pick(
        &[(17, "Windows XP"), (23, "Windows Vista or 7"), (26, "Windows 8"), (30, "Windows 10"), (31, "Windows 11")],
        version,
        "version",
    );
    let exe = utf16le(b.get(16..76)?);
    o.both("executable", exe);
    o.kv("format", format!("version {version} ({system})"));
    o.kv("path hash", format!("{:08X}", le(b, 76, 4)?));
    // Where the last run times and the run count lie, by version.
    let (times, runs) = match version {
        17 => (120..128, 144),
        23 => (128..136, 152),
        _ if z(b, 84, 4) == 304 => (128..192, 208),
        _ => (128..192, 200),
    };
    let count = le(b, runs, 4)?;
    o.both("run count", util::counted(count as usize, "run", "runs"));
    let ran: Vec<String> = times.step_by(8).filter_map(|at| filetime(z(b, at, 8))).collect();
    if let Some(t) = ran.first() {
        o.kv("last run", t.clone());
    }
    if ran.len() > 1 {
        o.kv("earlier runs", ran[1..].join(", "));
    }
    // The volumes: device path, serial number, creation time.
    let (vols, vol_count) = (z(b, 108, 4) as usize, z(b, 112, 4) as usize);
    let entry = match version {
        17 => 40,
        23 | 26 => 104,
        _ => 96,
    };
    for i in 0..vol_count.min(8) {
        let Some(v) = vols.checked_add(i * entry).and_then(|at| b.get(at..at + 20)) else { break };
        let path = vols.checked_add(z(v, 0, 4) as usize).and_then(|at| b.get(at..));
        let path = path.map(|p| utf16le(&p[..p.len().min(2 * z(v, 4, 4) as usize)])).unwrap_or_default();
        let made = filetime(z(v, 8, 8)).map(|t| format!(" · created {t}")).unwrap_or_default();
        o.kv("volume", format!("{path} · serial {:08X}{made}", z(v, 16, 4)));
    }
    // The file names: UTF-16 strings, one after another.
    let (at, len) = (z(b, 100, 4) as usize, z(b, 104, 4) as usize);
    let names = at.checked_add(len).and_then(|end| b.get(at..end)).unwrap_or_default();
    let units: Vec<u16> = names.as_chunks::<2>().0.iter().map(|u| u16::from_le_bytes([u[0], u[1]])).collect();
    let all: Vec<&[u16]> = units.split(|u| *u == 0).filter(|s| !s.is_empty()).collect();
    o.kv("files referenced", all.len().to_string());
    let rows = all.iter().take(ROWS).map(|s| vec![line(String::from_utf16_lossy(s).as_bytes())]);
    o.table(&["file referenced"], rows.collect(), all.len());
    Some(o)
}

// ---- Apple crash reports ----

/// The header line of an `.ips` report: one JSON object that names its
/// `bug_type`, and what follows it.
fn ips_header(text: &str) -> Option<(serde_json::Value, &str)> {
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    let first = first.trim();
    if !first.starts_with('{') || first.len() > 8192 {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(first).ok()?;
    (v.get("bug_type").is_some() && (v.get("timestamp").is_some() || v.get("app_name").is_some())).then_some((v, rest))
}

/// A JSON value as a person reads it: a string bare, anything else as written.
fn plain(v: &serde_json::Value) -> String {
    match v {
        serde_json::Value::String(s) => line(s.as_bytes()),
        serde_json::Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// An Apple crash report as a crash report reads: the process, the
/// system, the exception, and the crashed thread's frames by image and
/// symbol. An older report is already that text; its facts are lifted
/// from its `Key: value` lines.
fn ips(src: &Src) -> Option<Out> {
    let bytes = src.upto(0, 8 << 20);
    let all = String::from_utf8_lossy(&bytes);
    let mut o = Out::default();
    let Some((header, rest)) = ips_header(all.trim_start()) else {
        return ips_text(&all, o);
    };
    let field = |v: &serde_json::Value, k: &str| v.get(k).map(plain).filter(|s| !s.is_empty());
    let Ok(body) = serde_json::from_str::<serde_json::Value>(rest) else {
        // A JSON header over a plain report, or over a cut body.
        for (k, key) in [("process", "app_name"), ("version", "app_version"), ("system", "os_version")] {
            o.meta.extend(field(&header, key).map(|v| (k.to_string(), v)));
        }
        o.meta.extend(field(&header, "timestamp").map(|v| ("captured".to_string(), v)));
        return ips_text(rest, o);
    };
    let at = |path: &[&str]| path.iter().try_fold(&body, |v, k| v.get(k)).map(plain).filter(|s| !s.is_empty());
    let process = at(&["procName"]).or_else(|| field(&header, "app_name")).or_else(|| field(&header, "name"));
    let mut lines = Vec::new();
    let mut say = |o: &mut Out, k: &str, label: &str, v: Option<String>, lead: bool| {
        let Some(v) = v else { return };
        lines.push(format!("{:<18}{v}", format!("{label}:")));
        if lead {
            o.lead(v.clone());
        }
        o.kv(k, v);
    };
    let pid = at(&["pid"]).map(|p| format!(" [{p}]")).unwrap_or_default();
    say(&mut o, "process", "Process", process.map(|p| format!("{p}{pid}")), true);
    say(&mut o, "path", "Path", at(&["procPath"]), false);
    say(
        &mut o,
        "identifier",
        "Identifier",
        at(&["bundleInfo", "CFBundleIdentifier"]).or_else(|| field(&header, "bundleID")),
        false,
    );
    let version = match (at(&["bundleInfo", "CFBundleShortVersionString"]), at(&["bundleInfo", "CFBundleVersion"])) {
        (Some(v), Some(b)) => Some(format!("{v} ({b})")),
        (v, b) => v.or(b).or_else(|| field(&header, "app_version")),
    };
    say(&mut o, "version", "Version", version, false);
    say(&mut o, "parent process", "Parent Process", at(&["parentProc"]), false);
    say(&mut o, "captured", "Date/Time", at(&["captureTime"]).or_else(|| field(&header, "timestamp")), false);
    say(&mut o, "launched", "Launch Time", at(&["procLaunch"]), false);
    let os = match (at(&["osVersion", "train"]), at(&["osVersion", "build"])) {
        (Some(t), Some(b)) => Some(format!("{t} ({b})")),
        (t, _) => t.or_else(|| field(&header, "os_version")),
    };
    say(&mut o, "system", "OS Version", os, true);
    say(&mut o, "hardware", "Hardware Model", at(&["modelCode"]), false);
    say(&mut o, "cpu", "Code Type", at(&["cpuType"]), false);
    let exception = match (at(&["exception", "type"]), at(&["exception", "signal"])) {
        (Some(t), Some(s)) => Some(format!("{t} ({s})")),
        (t, s) => t.or(s),
    };
    say(&mut o, "exception", "Exception Type", exception, true);
    say(&mut o, "exception subtype", "Exception Subtype", at(&["exception", "subtype"]), false);
    say(&mut o, "exception codes", "Exception Codes", at(&["exception", "codes"]), false);
    let reason = match (at(&["termination", "namespace"]), at(&["termination", "indicator"])) {
        (Some(n), Some(i)) => Some(format!("{n}: {i}")),
        (n, i) => i.or(n),
    };
    say(&mut o, "termination", "Termination", reason, false);
    o.kv("report type", field(&header, "bug_type").unwrap_or_default());
    // The crashed thread: the one marked, else the one the report names.
    let images = body.get("usedImages").and_then(|v| v.as_array()).map(Vec::as_slice).unwrap_or_default();
    let threads = body.get("threads").and_then(|v| v.as_array()).map(Vec::as_slice).unwrap_or_default();
    let faulting = body.get("faultingThread").and_then(|v| v.as_u64()).map(|i| i as usize);
    let crashed = threads.iter().position(|t| t.get("triggered").and_then(|v| v.as_bool()) == Some(true)).or(faulting);
    o.kv("threads", threads.len().to_string());
    if let Some((i, t)) = crashed.and_then(|i| Some((i, threads.get(i)?))) {
        let queue = field(t, "queue").or_else(|| field(t, "name")).map(|q| format!(" ({q})")).unwrap_or_default();
        lines.push(String::new());
        lines.push(format!("Thread {i} Crashed{queue}:"));
        let frames = t.get("frames").and_then(|v| v.as_array()).map(Vec::as_slice).unwrap_or_default();
        for (n, f) in frames.iter().take(LIST).enumerate() {
            let image = f.get("imageIndex").and_then(|v| v.as_u64()).and_then(|i| images.get(i as usize));
            let name = image.and_then(|im| field(im, "name")).unwrap_or_else(|| "???".into());
            let addr = image.and_then(|im| im.get("base")?.as_u64()).unwrap_or(0)
                + f.get("imageOffset").and_then(|v| v.as_u64()).unwrap_or(0);
            let symbol = match (field(f, "symbol"), f.get("symbolLocation").and_then(|v| v.as_u64())) {
                (Some(s), Some(off)) => format!("{s} + {off}"),
                (Some(s), None) => s,
                (None, _) => format!(
                    "0x{:x} + {}",
                    addr - f.get("imageOffset").and_then(|v| v.as_u64()).unwrap_or(0),
                    plain(&f["imageOffset"])
                ),
            };
            lines.push(format!("{n:<4}{name:<32} 0x{addr:016x} {symbol}"));
            if n == 0 {
                o.kv("crashed in", format!("{name}: {symbol}"));
            }
        }
        if frames.len() > LIST {
            lines.push(format!("… and {} more frames", frames.len() - LIST));
        }
    }
    if !images.is_empty() {
        lines.push(String::new());
        lines.push(format!("Binary Images ({}):", images.len()));
        for im in images.iter().take(LIST) {
            let base = im.get("base").and_then(|v| v.as_u64()).unwrap_or(0);
            let [name, arch, uuid, path] = ["name", "arch", "uuid", "path"].map(|k| field(im, k).unwrap_or_default());
            lines.push(format!("0x{base:012x} {name:<32} {arch:<8} <{uuid}> {path}"));
        }
        if images.len() > LIST {
            lines.push(format!("… and {} more images", images.len() - LIST));
        }
    }
    let text = lines.join("\n");
    o.body = Some(Body::Text { lines: lines.len(), text, lang: None, mono: true });
    Some(o)
}

/// A plain-text crash report: its `Key: value` lines as facts, its text
/// as the body.
fn ips_text(text: &str, mut o: Out) -> Option<Out> {
    let field = |key: &str| {
        let found = text.lines().take(400).find_map(|l| l.strip_prefix(key)?.strip_prefix(':'));
        found.map(|v| line(v.as_bytes())).filter(|v| !v.is_empty())
    };
    for (k, key, lead) in [
        ("process", "Process", true),
        ("path", "Path", false),
        ("identifier", "Identifier", false),
        ("version", "Version", false),
        ("captured", "Date/Time", false),
        ("system", "OS Version", true),
        ("hardware", "Hardware Model", false),
        ("cpu", "Code Type", false),
        ("exception", "Exception Type", true),
        ("exception codes", "Exception Codes", false),
        ("termination", "Termination Reason", false),
        ("crashed thread", "Crashed Thread", false),
    ] {
        if let Some(v) = field(key).filter(|_| o.get(k).is_none()) {
            if lead {
                o.lead(v.clone());
            }
            o.kv(k, v);
        }
    }
    if o.meta.is_empty() {
        return None;
    }
    let (text, cut) = util::cap_text(text.trim_start());
    if cut {
        o.note("the report is long: its first part is shown");
    }
    o.body = Some(Body::Text { lines: text.lines().count(), text, lang: None, mono: true });
    Some(o)
}

// ---- systemd journal ----

const PRIORITIES: [&str; 8] = ["emergency", "alert", "critical", "error", "warning", "notice", "info", "debug"];

/// A journal file: its state, ids and time span from the header, then
/// its first entries — each entry's fields are data objects of
/// `FIELD=value`; the ones a log line is made of are read, the rest
/// skipped by their first bytes. Every offset is the file's claim and is
/// checked; the walk is bounded.
fn journal(src: &Src) -> Option<Out> {
    let h = src.upto(0, 272);
    if !h.starts_with(b"LPKSHHRH") || h.len() < 208 {
        return None;
    }
    let mut o = Out::default();
    let incompatible = z(&h, 12, 4);
    o.both("state", pick(&[(0, "offline"), (1, "online"), (2, "archived")], u64::from(h[16]), "state"));
    let features = [
        flags(z(&h, 8, 4), &[(1, "sealed"), (2, "tail entry boot id"), (4, "sealed continuously")]),
        flags(incompatible, &[(1, "XZ"), (2, "LZ4"), (4, "keyed hash"), (8, "Zstandard"), (16, "compact")]),
    ];
    let features: Vec<&str> = features.iter().map(String::as_str).filter(|f| !f.is_empty()).collect();
    if !features.is_empty() {
        o.kv("features", features.join(", "));
    }
    for (k, at) in [("file id", 24), ("machine id", 40), ("boot id", 56), ("sequence id", 72)] {
        o.kv(k, hex(&h[at..at + 16]));
    }
    let entries = z(&h, 152, 8);
    o.both("entries", util::counted(entries as usize, "entry", "entries"));
    o.kv("objects", z(&h, 144, 8).to_string());
    o.kv("sequence numbers", format!("{} to {}", z(&h, 168, 8), z(&h, 160, 8)));
    let when = |us: u64| crate::binkit::unix_time(us / 1_000_000);
    if let (Some(a), Some(b)) = (when(z(&h, 184, 8)), when(z(&h, 192, 8))) {
        o.kv("first entry", a);
        o.kv("last entry", b.clone());
        o.lead(format!("until {b}"));
    }
    // The entry arrays, chained: each lists entry offsets in order.
    let compact = incompatible & 16 != 0;
    let width = if compact { 4 } else { 8 };
    let (mut offsets, mut array) = (Vec::new(), z(&h, 176, 8));
    for _ in 0..64 {
        let Some(a) = src.at(array, 24).filter(|a| a[0] == 6 && offsets.len() < LIST) else { break };
        let items = z(&a, 8, 8).saturating_sub(24).min(((LIST - offsets.len()) * width) as u64);
        let items = src.upto(array + 24, items as usize);
        offsets.extend(items.chunks_exact(width).map(|i| z(i, 0, width)).filter(|off| *off != 0));
        array = z(&a, 16, 8);
    }
    let mut rows = Vec::new();
    for off in offsets {
        let Some(e) = src.at(off, 64).filter(|e| e[0] == 3) else { continue };
        let step = if compact { 4 } else { 16 };
        let items = src.upto(off + 64, z(&e, 8, 8).saturating_sub(64).min(64 * step as u64) as usize);
        let mut fields: HashMap<&str, String> = HashMap::new();
        for item in items.chunks_exact(step) {
            // A data object: its header, then the payload `FIELD=value`.
            let at = z(item, 0, width);
            let start = if compact { 72 } else { 64 };
            let d = src.upto(at, start + 2048);
            if d.len() <= start || d[0] != 1 {
                continue;
            }
            let len = (z(&d, 8, 8).saturating_sub(start as u64) as usize).min(d.len() - start);
            let payload = &d[start..start + len];
            const WANTED: [&str; 5] = ["MESSAGE", "SYSLOG_IDENTIFIER", "_COMM", "_PID", "PRIORITY"];
            let Some(key) =
                WANTED.iter().find(|k| payload.starts_with(k.as_bytes()) && payload.get(k.len()) == Some(&b'='))
            else {
                continue;
            };
            // A compressed payload is not `FIELD=value` and never matches.
            fields.insert(key, line(&payload[key.len() + 1..]));
        }
        let take = |k: &str| fields.get(k).cloned().unwrap_or_default();
        let priority =
            take("PRIORITY").parse::<usize>().ok().and_then(|p| PRIORITIES.get(p)).copied().unwrap_or_default();
        let who = if take("SYSLOG_IDENTIFIER").is_empty() { take("_COMM") } else { take("SYSLOG_IDENTIFIER") };
        rows.push(vec![
            when(z(&e, 24, 8)).unwrap_or_default(),
            who,
            take("_PID"),
            priority.to_string(),
            take("MESSAGE"),
        ]);
    }
    o.table(&["time", "identifier", "pid", "priority", "message"], rows, entries as usize);
    Some(o)
}

// ---- utmp, wtmp, btmp ----

const UT_TYPES: [&str; 10] = [
    "empty",
    "run level",
    "boot",
    "new time",
    "old time",
    "init process",
    "login process",
    "user process",
    "dead process",
    "accounting",
];

/// Login records as glibc writes them on Linux: 384 bytes each. A file
/// of another size, or whose records are not ones, is not one.
fn utmp(src: &Src) -> Option<Out> {
    const R: u64 = 384;
    let size = src.size();
    if size == 0 || !size.is_multiple_of(R) {
        return None;
    }
    let total = (size / R) as usize;
    let b = src.upto(0, total.min(ROWS) * R as usize);
    let sane = |r: &[u8]| z(r, 0, 4) <= 9 && (z(r, 340, 4) == 0 || crate::binkit::unix_time(z(r, 340, 4)).is_some());
    if !b.as_chunks::<{ R as usize }>().0.iter().take(32).all(|r| sane(r)) {
        return None;
    }
    let mut o = Out::default();
    o.both("records", util::counted(total, "record", "records"));
    let (mut users, mut times) = (Vec::new(), Vec::new());
    let rows: Vec<Vec<String>> = b
        .as_chunks::<{ R as usize }>()
        .0
        .iter()
        .map(|r| {
            let kind = z(r, 0, 2) as usize;
            let user = cstr(&r[44..76]);
            if kind == 7 && !users.contains(&user) {
                users.push(user.clone());
            }
            let time = crate::binkit::unix_time(z(r, 340, 4));
            times.extend(time.clone());
            // An IPv4 address is the first word alone; all four are IPv6.
            let a = &r[348..364];
            let addr = if a.iter().all(|c| *c == 0) {
                String::new()
            } else if a[4..].iter().all(|c| *c == 0) {
                format!("{}.{}.{}.{}", a[0], a[1], a[2], a[3])
            } else {
                std::net::Ipv6Addr::from(<[u8; 16]>::try_from(a).unwrap_or_default()).to_string()
            };
            vec![
                time.unwrap_or_default(),
                UT_TYPES.get(kind).copied().unwrap_or("unknown").to_string(),
                user,
                cstr(&r[8..40]),
                cstr(&r[76..332]),
                addr,
                z(r, 4, 4).to_string(),
                cstr(&r[40..44]),
            ]
        })
        .collect();
    if !users.is_empty() {
        o.kv("users", users.join(", "));
    }
    if let (Some(a), Some(b)) = (times.first(), times.last()) {
        o.kv("first record", a.clone());
        o.kv("last record shown", b.clone());
    }
    o.table(&["time", "type", "user", "line", "host", "address", "pid", "id"], rows, total);
    Some(o)
}

// ---- perf.data ----

const PERF_FEATURES: [&str; 32] = [
    "reserved",
    "tracing data",
    "build ids",
    "hostname",
    "OS release",
    "perf version",
    "architecture",
    "CPU count",
    "CPU description",
    "CPU id",
    "total memory",
    "command line",
    "event descriptions",
    "CPU topology",
    "NUMA topology",
    "branch stack",
    "PMU mappings",
    "group descriptions",
    "AUX trace",
    "stat",
    "cache",
    "sample time",
    "memory topology",
    "clock id",
    "directory format",
    "BPF programs",
    "BTF",
    "compressed",
    "CPU PMU capabilities",
    "clock data",
    "hybrid topology",
    "PMU capabilities",
];

/// A perf profile: the header's sections, the features it carries, and
/// what the simple ones say — the host, its kernel, perf's version, the
/// machine, the command recorded and the events sampled.
fn perfdata(src: &Src) -> Option<Out> {
    let h = src.at(0, 16)?;
    let big = match &h[..8] {
        b"PERFILE2" => false,
        b"2ELIFREP" => true,
        _ => return None,
    };
    let n = |b: &[u8], at: usize, len: usize| num(b, at, len, big).unwrap_or(0);
    let mut o = Out::default();
    o.kv("byte order", if big { "big-endian" } else { "little-endian" });
    // A piped profile has no sections: its header is 16 bytes and events follow.
    let Some(h) = src.at(0, 104).filter(|h| n(h, 8, 8) >= 104) else {
        o.lead("pipe mode");
        o.kv("layout", "pipe mode: events follow a 16-byte header");
        return Some(o);
    };
    let (attr_size, attrs, data_at, data_size) = (n(&h, 16, 8), n(&h, 32, 8), n(&h, 40, 8), n(&h, 48, 8));
    let events = attrs.checked_div(attr_size).unwrap_or(0);
    o.kv("events", events.to_string());
    o.both("samples", format!("{} of samples", util::size(data_size)));
    o.kv("data", format!("{} at 0x{data_at:x}", util::size(data_size)));
    // The features: one bit each, and after the data one section per bit.
    let bits: Vec<usize> = (0..256).filter(|i| n(&h, 72 + i / 64 * 8, 8) >> (i % 64) & 1 == 1).collect();
    let table = src.upto(data_at.saturating_add(data_size), bits.len() * 16);
    // perf's string: a length, then that many bytes, NUL padded.
    let string =
        |b: &[u8], at: usize| cstr(b.get(at + 4..(at + 4).saturating_add(n(b, at, 4) as usize)).unwrap_or_default());
    let mut nodes = Vec::new();
    let mut rows = Vec::new();
    for (i, bit) in bits.iter().enumerate() {
        let (at, size) = (n(&table, i * 16, 8), n(&table, i * 16 + 8, 8));
        let s = src.upto(at, size.min(64 << 10) as usize);
        let said = match bit {
            3..=6 | 8 | 9 => string(&s, 0),
            7 => format!("{} online of {}", n(&s, 4, 4), n(&s, 0, 4)),
            10 => util::size(n(&s, 0, 8).saturating_mul(1024)),
            11 => {
                let (mut at, mut args) = (4usize, Vec::new());
                for _ in 0..n(&s, 0, 4).min(256) {
                    args.push(string(&s, at));
                    at += 4 + n(&s, at, 4) as usize;
                }
                args.join(" ")
            }
            12 => {
                // Each event: its attribute, a count of ids, its name, the ids.
                let (count, attr) = (n(&s, 0, 4), n(&s, 4, 4) as usize);
                let (mut at, mut names) = (8usize, Vec::new());
                for _ in 0..count.min(64) {
                    let ids = n(&s, at + attr, 4) as usize;
                    names.push(string(&s, at + attr + 4));
                    at += attr + 8 + n(&s, at + attr + 4, 4) as usize + ids * 8;
                }
                names.join(", ")
            }
            _ => util::size(size),
        };
        match bit {
            3 => o.kv("hostname", said.clone()),
            4 => o.kv("os release", said.clone()),
            5 => o.kv("perf version", said.clone()),
            6 => o.both("architecture", said.clone()),
            8 => o.kv("cpu", said.clone()),
            11 => o.both("command", said.clone()),
            12 => o.kv("event names", said.clone()),
            _ => {}
        }
        rows.push((PERF_FEATURES.get(*bit).map_or(format!("feature {bit}"), |f| f.to_string()), said));
    }
    group(&mut nodes, "features", bits.len(), rows);
    o.tree(nodes);
    Some(o)
}

// ---- gcov ----

/// A gcov file's kind (`true`: a notes file) and byte order, when its
/// magic and the version after it are ones GCC writes.
fn gcov_magic(head: &[u8]) -> Option<(bool, bool)> {
    let (notes, big) = match head.get(..4)? {
        b"gcno" => (true, true),
        b"oncg" => (true, false),
        b"gcda" => (false, true),
        b"adcg" => (false, false),
        _ => return None,
    };
    let v = head.get(4..8)?;
    (v.iter().all(u8::is_ascii_graphic) && v.iter().filter(|c| c.is_ascii_digit()).count() >= 2).then_some((notes, big))
}

/// gcov data: the GCC that wrote it, then its records — a notes file's
/// functions by name and source, a counts file's functions with their
/// counters and how many of them ran.
fn gcov(src: &Src) -> Option<Out> {
    let b = src.upto(0, 16 << 20);
    let (notes, big) = gcov_magic(&b)?;
    let n = |at: usize| num(&b, at, 4, big);
    let mut o = Out::default();
    o.lead(if notes { "notes (the program's graph)" } else { "counts (one or more runs)" });
    // The version's four characters: `B33*` is GCC 13.3, `408*` GCC 4.8.
    let mut v: Vec<u8> = b[4..8].to_vec();
    if !big {
        v.reverse();
    }
    let digit = |c: u8| u32::from(c.wrapping_sub(b'0'));
    let (major, minor) = if v[0].is_ascii_uppercase() {
        (u32::from(v[0] - b'A') * 10 + digit(v[1]), digit(v[2]))
    } else {
        (digit(v[0]), digit(v[1]) * 10 + digit(v[2]))
    };
    let status = pick(&[(42, "release"), (101, "experimental"), (112, "prerelease")], u64::from(v[3]), "status");
    o.both("written by", format!("GCC {major}.{minor} ({status})"));
    o.kv("byte order", if big { "big-endian" } else { "little-endian" });
    o.kv("stamp", format!("0x{:08x}", n(8)?));
    // GCC 12 counts lengths in bytes and adds a checksum; before, words.
    let unit = if major >= 12 { 1 } else { 4 };
    // A string: its length, then its bytes — padded to a word before GCC 12.
    let string = |at: usize| -> Option<(String, usize)> {
        let len = n(at)? as usize * unit;
        Some((
            cstr(b.get(at + 4..(at + 4).checked_add(len)?)?),
            at + 4 + if unit == 1 { len } else { len.next_multiple_of(4) },
        ))
    };
    let mut at = if major >= 12 { 16 } else { 12 };
    if notes && major >= 9 {
        let (cwd, next) = string(at)?;
        o.kv("compiled in", cwd);
        at = next;
    }
    if notes && major >= 8 {
        at += 4;
    }
    let (mut rows, mut functions, mut counters, mut ran) = (Vec::new(), 0usize, 0u64, 0u64);
    for _ in 0..1 << 20 {
        let (Some(tag), Some(len)) = (n(at), n(at + 4)) else { break };
        if tag == 0 {
            break;
        }
        // A negative length is a run of counters that are all zero.
        let zeros = len as u32 as i32 <= 0 && tag & 0xffff_0000 >= 0x01a1_0000 && tag >> 24 == 1;
        let bytes = if zeros { 0 } else { len as usize * unit };
        let body = at + 8;
        match tag {
            0x0100_0000 => {
                functions += 1;
                if rows.len() < ROWS {
                    let ident = format!("0x{:08x}", n(body).unwrap_or(0));
                    let named = || -> Option<Vec<String>> {
                        let (name, next) = string(body + 12)?;
                        let (file, next) = string(next + if major >= 8 { 4 } else { 0 })?;
                        Some(vec![ident.clone(), name, format!("{file}:{}", n(next)?)])
                    };
                    rows.push(
                        named().filter(|_| notes).unwrap_or_else(|| vec![ident.clone(), String::new(), String::new()]),
                    );
                }
            }
            0xa100_0000 if !notes && major >= 9 => o.kv("runs", n(body).unwrap_or(0).to_string()),
            t if t >> 24 == 1 && t & 0xffff_0000 >= 0x01a1_0000 && !notes => {
                let count = if zeros {
                    u64::from((len as u32 as i32).unsigned_abs()) * unit as u64 / 8
                } else {
                    bytes as u64 / 8
                };
                let nonzero =
                    (0..bytes / 8).filter(|i| num(&b, body + i * 8, 8, big).is_some_and(|c| c != 0)).count() as u64;
                counters += count;
                ran += nonzero;
                if let Some(row) = rows.last_mut().filter(|_| functions <= ROWS) {
                    let had: u64 = row[1].parse().unwrap_or(0);
                    let hit: u64 = row[2].parse().unwrap_or(0);
                    (row[1], row[2]) = ((had + count).to_string(), (hit + nonzero).to_string());
                }
            }
            _ => {}
        }
        let Some(next) = body.checked_add(bytes) else { break };
        at = next;
    }
    o.both("functions", util::counted(functions, "function", "functions"));
    if notes {
        o.table(&["ident", "function", "source"], rows, functions);
    } else {
        o.kv("counters", format!("{counters}, {ran} of them counted something"));
        o.table(&["function ident", "counters", "counted"], rows, functions);
    }
    Some(o)
}

// ---- LLVM profile data ----

/// An LLVM profile's kind (`indexed`, `raw`, `raw (32-bit)`) and byte
/// order, by its magic.
fn llvm_magic(head: &[u8]) -> Option<(&'static str, bool)> {
    let m = head.get(..8)?;
    let kind = |m: &[u8]| match m {
        b"\xfflprofi\x81" => Some("indexed"),
        b"\xfflprofr\x81" => Some("raw"),
        b"\xfflprofR\x81" => Some("raw (32-bit)"),
        _ => None,
    };
    let mut rev: [u8; 8] = m.try_into().ok()?;
    rev.reverse();
    kind(m).map(|k| (k, true)).or_else(|| kind(&rev).map(|k| (k, false)))
}

const PROF_VARIANTS: [(u64, &str); 8] = [
    (1 << 56, "IR-level instrumentation"),
    (1 << 57, "context-sensitive"),
    (1 << 58, "entry-block instrumentation"),
    (1 << 59, "debug-info correlation"),
    (1 << 60, "byte coverage"),
    (1 << 61, "function entry only"),
    (1 << 62, "memory profile"),
    (1 << 63, "temporal profile"),
];

/// LLVM profile data: indexed (what `llvm-profdata merge` writes) or raw
/// (what an instrumented program writes), its version and the kinds of
/// instrumentation it holds; a raw one's counts of functions and
/// counters, and its function names when they are not compressed.
fn llvmprof(src: &Src) -> Option<Out> {
    let h = src.upto(0, 160);
    let (kind, big) = llvm_magic(&h)?;
    let n = |i: usize| num(&h, i * 8, 8, big).unwrap_or(0);
    let mut o = Out::default();
    o.both("kind", format!("{kind} profile"));
    let version = n(1) & 0x00ff_ffff_ffff_ffff;
    o.both("version", format!("version {version}"));
    let variant = flags(n(1) & !0x00ff_ffff_ffff_ffff, &PROF_VARIANTS);
    o.kv("instrumentation", if variant.is_empty() { "front-end (source-based coverage)".into() } else { variant });
    o.kv("byte order", if big { "big-endian" } else { "little-endian" });
    if kind == "indexed" {
        o.kv("hash", pick(&[(0, "MD5")], n(3), "hash type"));
        return Some(o);
    }
    // The raw header grew a field at a time: where each version keeps its
    // counts, and how long one function's record is.
    let (ids, data, counters, names, header, record) = match version {
        5 => (0, 2, 4, 6, 10, 48),
        6 | 7 => (n(2), 3, 5, 7, 11, 48),
        8 => (n(2), 3, 5, 7, 11, 48),
        9 => (n(2), 3, 5, 9, 14, 64),
        10 => (n(2), 3, 5, 9, 16, 64),
        _ => {
            o.note(format!(
                "version {version} is newer than the layouts this reader counts: its header's facts are shown"
            ));
            return Some(o);
        }
    };
    if kind != "raw" {
        return Some(o);
    }
    o.both("functions", util::counted(n(data) as usize, "function", "functions"));
    o.kv("counters", n(counters).to_string());
    o.kv("names", util::size(n(names)));
    // Names follow the records, the counters and (from version 9) the
    // bitmap bytes, each padded as the header says.
    let bitmap = if version >= 9 { n(7).saturating_add(n(8)) } else { 0 };
    let at = [n(data).saturating_mul(record), n(4), n(counters).saturating_mul(8), n(6), bitmap]
        .iter()
        .fold((header * 8) as u64 + ids, |at, part| at.saturating_add(*part));
    let block = src.upto(at, n(names).min(1 << 20) as usize);
    // One block of names: its length, its compressed length (zero: plain),
    // then the names, each ended by a byte of one.
    let leb = |at: &mut usize| -> Option<u64> {
        let mut v = 0u64;
        for i in 0..9 {
            let c = *block.get(*at)?;
            *at += 1;
            v |= u64::from(c & 0x7f) << (7 * i);
            if c & 0x80 == 0 {
                return Some(v);
            }
        }
        None
    };
    let mut p = 0;
    if let (Some(len), Some(0)) = (leb(&mut p), leb(&mut p))
        && let Some(plain) = block.get(p..p.saturating_add(len as usize))
    {
        let all: Vec<&[u8]> = plain.split(|c| *c == 1).filter(|s| !s.is_empty()).collect();
        let rows = all.iter().take(ROWS).map(|s| vec![line(s)]);
        o.table(&["function"], rows.collect(), all.len());
    } else if !block.is_empty() {
        o.note("its function names are compressed: counts only");
    }
    Some(o)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(b: &mut [u8], at: usize, v: u64, len: usize) {
        b[at..at + len].copy_from_slice(&v.to_le_bytes()[..len]);
    }

    fn utf16(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    /// Everything a view says, as one text to look into.
    fn said(o: &Out) -> String {
        let mut s = format!("{} | {}", o.label.clone().unwrap_or_default(), o.lead.join(" · "));
        for (k, v) in &o.meta {
            s.push_str(&format!("\n{k} = {v}"));
        }
        match &o.body {
            Some(Body::Tree { nodes }) => {
                nodes.iter().for_each(|n| s.push_str(&format!("\n{} : {}", n.label, n.value)))
            }
            Some(Body::Table { rows, .. }) => rows.iter().for_each(|r| s.push_str(&format!("\n{}", r.join(" | ")))),
            Some(Body::Text { text, .. }) => s.push_str(text),
            _ => {}
        }
        s
    }

    /// The file is named `id` by its content, reads as a view that says
    /// every one of `wants`, and no cut or flipped byte of it panics.
    fn check(id: &str, name: &str, bytes: &[u8], wants: &[&str]) {
        assert_eq!(crate::detect::detect_name(bytes, name).format.id, id, "{name} is detected");
        let o = read(id, &Src::mem(bytes), name).unwrap_or_else(|| panic!("{id} has a view"));
        let text = said(&o);
        for want in wants {
            assert!(text.contains(want), "{id} says {want:?}:\n{text}");
        }
        for cut in (0..bytes.len()).step_by(bytes.len() / 600 + 1) {
            read(id, &Src::mem(&bytes[..cut]), name);
        }
        for at in (0..bytes.len()).step_by(bytes.len() / 600 + 1) {
            let mut bad = bytes.to_vec();
            bad[at] ^= 0xff;
            read(id, &Src::mem(&bad), name);
        }
    }

    #[test]
    fn a_minidump_names_the_exception_and_the_module_it_hit() {
        let mut b = vec![0u8; 0x400];
        b[..4].copy_from_slice(b"MDMP");
        put(&mut b, 4, 0xa793, 4);
        put(&mut b, 8, 3, 4);
        put(&mut b, 12, 0x20, 4);
        put(&mut b, 20, 1_796_376_600, 4);
        // The directory: system info at 0x100, exception at 0x180, modules at 0x240.
        for (i, (kind, size, rva)) in
            [(7u64, 56u64, 0x100u64), (6, 168, 0x180), (4, 112, 0x240)].into_iter().enumerate()
        {
            put(&mut b, 0x20 + 12 * i, kind, 4);
            put(&mut b, 0x24 + 12 * i, size, 4);
            put(&mut b, 0x28 + 12 * i, rva, 4);
        }
        put(&mut b, 0x100, 9, 2);
        b[0x106] = 8;
        put(&mut b, 0x108, 10, 4);
        put(&mut b, 0x110, 19045, 4);
        put(&mut b, 0x114, 2, 4);
        put(&mut b, 0x180, 4242, 4);
        put(&mut b, 0x188, 0xc000_0005, 4);
        put(&mut b, 0x180 + 24, 0x1_4000_1234, 8);
        put(&mut b, 0x240, 1, 4);
        put(&mut b, 0x244, 0x1_4000_0000, 8);
        put(&mut b, 0x24c, 0x10000, 4);
        put(&mut b, 0x244 + 20, 0x300, 4);
        let name = utf16("C:\\Program Files\\App\\app.exe");
        put(&mut b, 0x300, name.len() as u64, 4);
        b[0x304..0x304 + name.len()].copy_from_slice(&name);
        check("minidump", "crash.dmp", &b, &["ACCESS_VIOLATION", "app.exe", "19045", "2026-12-04"]);
    }

    #[test]
    fn a_kernel_dump_and_a_pdb_say_what_a_debugger_asks() {
        let mut b = vec![0u8; 0x2000];
        b[..8].copy_from_slice(b"PAGEDU64");
        put(&mut b, 8, 15, 4);
        put(&mut b, 12, 19045, 4);
        check("pagedump", "MEMORY.DMP", &b, &["19045"]);

        // An MSF of 512-byte pages: the header, a free map, the block map
        // (page 2), the directory (page 3) and the PDB info stream (page 4).
        let mut b = vec![0u8; 5 * 512];
        b[..32].copy_from_slice(MSF7);
        for (at, v) in [(32, 512u64), (36, 1), (40, 5), (44, 20), (52, 2)] {
            put(&mut b, at, v, 4);
        }
        put(&mut b, 2 * 512, 3, 4);
        for (i, v) in [2u64, 0, 28, 4].into_iter().enumerate() {
            put(&mut b, 3 * 512 + 4 * i, v, 4);
        }
        put(&mut b, 4 * 512, 20_000_404, 4);
        put(&mut b, 4 * 512 + 4, 1_796_376_600, 4);
        put(&mut b, 4 * 512 + 8, 3, 4);
        b[4 * 512 + 12..4 * 512 + 28].copy_from_slice(&[0x11; 16]);
        check(
            "mspdb",
            "app.pdb",
            &b,
            &["2 streams", "age = 3", "11111111-1111-1111-1111-111111111111", "111111111111111111111111111111113"],
        );
    }

    #[test]
    fn a_heap_dump_counts_its_records() {
        let mut b = b"JAVA PROFILE 1.0.2\0".to_vec();
        b.extend(8u32.to_be_bytes());
        b.extend(1_796_376_600_000u64.to_be_bytes());
        let record = |tag: u8, body: &[u8]| {
            [vec![tag], vec![0; 4], (body.len() as u32).to_be_bytes().to_vec(), body.to_vec()].concat()
        };
        b.extend(record(1, &[&7u64.to_be_bytes()[..], b"com/example/Main"].concat()));
        b.extend(record(
            2,
            &[&1u32.to_be_bytes()[..], &9u64.to_be_bytes(), &0u32.to_be_bytes(), &7u64.to_be_bytes()].concat(),
        ));
        b.extend(record(0x1c, &[0xff; 9]));
        check("hprof", "heap.hprof", &b, &["HPROF 1.0.2", "2026-12-04", "LOAD_CLASS", "com.example.Main"]);
    }

    #[test]
    fn windows_event_logs_list_their_records() {
        // The legacy log: a header, then one record with its source and computer.
        let mut rec = vec![0u8; 56];
        rec[4..8].copy_from_slice(b"LfLe");
        put(&mut rec, 8, 1, 4);
        put(&mut rec, 12, 1_796_376_600, 4);
        put(&mut rec, 16, 1_796_376_600, 4);
        put(&mut rec, 20, 7036, 4);
        put(&mut rec, 24, 4, 2);
        put(&mut rec, 26, 1, 2);
        rec.extend(utf16("Service Control Manager\0"));
        rec.extend(utf16("HOST\0"));
        put(&mut rec, 36, 0, 4);
        let strings_at = rec.len() as u64;
        put(&mut rec, 36, strings_at, 4);
        rec.extend(utf16("The service started.\0"));
        rec.resize((rec.len() + 4).next_multiple_of(4), 0);
        let len = rec.len() as u64;
        put(&mut rec, 0, len, 4);
        let at = rec.len() - 4;
        put(&mut rec, at, len, 4);
        let mut b = vec![0u8; 0x30];
        put(&mut b, 0, 0x30, 4);
        b[4..8].copy_from_slice(b"LfLe");
        for (at, v) in [(8, 1u64), (12, 1), (16, 0x30), (20, 0x30 + len), (24, 2), (28, 1), (44, 0x30)] {
            put(&mut b, at, v, 4);
        }
        b.extend(rec);
        check("evt", "System.evt", &b, &["Service Control Manager", "HOST", "7036", "2026-12-04"]);

        let mut b = vec![0u8; 0x1000 + 0x200];
        b[..8].copy_from_slice(b"ElfFile\0");
        put(&mut b, 24, 8, 8);
        put(&mut b, 32, 128, 4);
        put(&mut b, 36, 1, 2);
        put(&mut b, 38, 3, 2);
        put(&mut b, 40, 0x1000, 2);
        put(&mut b, 42, 1, 2);
        b[0x1000..0x1008].copy_from_slice(b"ElfChnk\0");
        put(&mut b, 0x1008, 1, 8);
        put(&mut b, 0x1010, 7, 8);
        check("evtx", "System.evtx", &b, &["record"]);
    }

    #[test]
    fn a_prefetch_file_names_its_program_and_its_runs() {
        let mut b = vec![0u8; 0x200];
        put(&mut b, 0, 17, 4);
        b[4..8].copy_from_slice(b"SCCA");
        put(&mut b, 12, 0x200, 4);
        let exe = utf16("APP.EXE");
        b[16..16 + exe.len()].copy_from_slice(&exe);
        put(&mut b, 76, 0xdead_beef, 4);
        put(&mut b, 100, 0x100, 4);
        let names = utf16("\\DEVICE\\HARDDISKVOLUME1\\APP\\APP.EXE\0");
        put(&mut b, 104, names.len() as u64, 4);
        b[0x100..0x100 + names.len()].copy_from_slice(&names);
        put(&mut b, 120, 116_444_736_000_000_000 + 1_796_376_600 * 10_000_000, 8);
        put(&mut b, 144, 5, 4);
        check("prefetch", "APP.EXE-DEADBEEF.pf", &b, &["APP.EXE", "5 runs", "2026-12-04", "HARDDISKVOLUME1"]);
        // A compressed one says so, with the size it expands to.
        let o = read("prefetch", &Src::mem(b"MAM\x04\0\x10\0\0garbage that is no huffman table"), "").unwrap();
        assert!(said(&o).contains("compressed"), "{}", said(&o));
    }

    #[test]
    fn an_apple_crash_report_reads_as_a_crash_summary() {
        let report = concat!(
            "{\"app_name\":\"Example\",\"timestamp\":\"2026-12-04 09:30:00.00 +0000\",\"app_version\":\"1.2\",\"bug_type\":\"309\",\"os_version\":\"macOS 15.1 (24B83)\"}\n",
            "{\"procName\":\"Example\",\"exception\":{\"type\":\"EXC_BAD_ACCESS\",\"signal\":\"SIGSEGV\"},\"faultingThread\":0,",
            "\"usedImages\":[{\"name\":\"Example\",\"base\":4294967296}],",
            "\"threads\":[{\"triggered\":true,\"frames\":[{\"imageIndex\":0,\"symbol\":\"main\",\"imageOffset\":4660}]}]}\n"
        );
        check(
            "applecrash",
            "Example-2026-12-04.ips",
            report.as_bytes(),
            &["Example", "EXC_BAD_ACCESS", "SIGSEGV", "main"],
        );
        let plain = "Process:               Example [123]\nIdentifier:            com.example.app\nException Type:        EXC_CRASH (SIGABRT)\nCrashed Thread:        0\n\nThread 0 Crashed:\n0   Example   0x0000000100001234 main + 20\n";
        check("applecrash", "Example.crash", plain.as_bytes(), &["Example", "EXC_CRASH (SIGABRT)"]);
    }

    #[test]
    fn login_records_and_a_journal_header_are_read() {
        let mut b = vec![0u8; 2 * 384];
        for (i, (kind, user, time)) in
            [(2u64, "reboot", 1_796_376_000u64), (7, "user", 1_796_376_600)].into_iter().enumerate()
        {
            let r = &mut b[i * 384..(i + 1) * 384];
            put(r, 0, kind, 4);
            put(r, 4, 4242, 4);
            r[8..12].copy_from_slice(b"tty1");
            r[44..44 + user.len()].copy_from_slice(user.as_bytes());
            r[76..80].copy_from_slice(b"host");
            put(r, 340, time, 4);
        }
        check("utmp", "wtmp", &b, &["2 records", "user", "host", "tty1", "2026-12-04 09:30:00"]);
        assert!(read("utmp", &Src::mem(b"not login records"), "wtmp").is_none());

        let mut b = vec![0u8; 272];
        b[..8].copy_from_slice(b"LPKSHHRH");
        b[16] = 1;
        put(&mut b, 88, 272, 8);
        check("journal", "system.journal", &b, &["online"]);
    }

    #[test]
    fn profiles_and_coverage_data_say_who_wrote_them() {
        let mut b = vec![0u8; 104 + 32];
        b[..8].copy_from_slice(b"PERFILE2");
        put(&mut b, 8, 104, 8);
        put(&mut b, 16, 136, 8);
        check("perfdata", "perf.data", &b, &["samples"]);

        // A GCC 13 notes file: the working directory, then one function.
        let mut b = b"oncg*33B".to_vec();
        let word = |b: &mut Vec<u8>, v: u32| b.extend(v.to_le_bytes());
        for v in [0x6c99_c255, 0, 7] {
            word(&mut b, v);
        }
        b.extend(b"/build\0");
        word(&mut b, 1);
        let mut f = Vec::new();
        for v in [0x0670_72eb, 1, 2, 5] {
            word(&mut f, v);
        }
        f.extend(b"main\0");
        word(&mut f, 0);
        word(&mut f, 4);
        f.extend(b"m.c\0");
        for v in [2, 13, 2, 40] {
            word(&mut f, v);
        }
        word(&mut b, 0x0100_0000);
        word(&mut b, f.len() as u32);
        b.extend(f);
        check("gcov", "m.gcno", &b, &["GCC 13.3 (release)", "/build", "1 function", "main | m.c:2"]);

        let mut b = 0xff6c_7072_6f66_7281u64.to_le_bytes().to_vec();
        b.extend(9u64.to_le_bytes());
        b.resize(128, 0);
        check("llvmprof", "default.profraw", &b, &["raw", "version 9"]);
    }
}
