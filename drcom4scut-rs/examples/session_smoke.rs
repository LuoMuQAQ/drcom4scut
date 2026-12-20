//! Offline release host. The core's test peer is feature-gated and cannot be
//! selected by any command-line option in the official GUI.
use std::path::PathBuf;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Thread32First, Thread32Next, TH32CS_SNAPTHREAD, THREADENTRY32,
};
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetProcessHandleCount, GetProcessTimes,
};

fn sample(cycle: usize) {
    unsafe {
        let mut handles = 0;
        GetProcessHandleCount(GetCurrentProcess(), &mut handles).unwrap();
        let mut memory = PROCESS_MEMORY_COUNTERS_EX::default();
        let cb = std::mem::size_of_val(&memory) as u32;
        memory.cb = cb;
        GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut memory as *mut _ as *mut PROCESS_MEMORY_COUNTERS,
            cb,
        )
        .unwrap();
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0).unwrap();
        let mut entry = THREADENTRY32 {
            dwSize: std::mem::size_of::<THREADENTRY32>() as u32,
            ..Default::default()
        };
        let mut threads = 0;
        if Thread32First(snap, &mut entry).is_ok() {
            loop {
                if entry.th32OwnerProcessID == std::process::id() {
                    threads += 1;
                }
                if Thread32Next(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
        let mut created = Default::default();
        let mut exited = Default::default();
        let mut kernel = Default::default();
        let mut user = Default::default();
        GetProcessTimes(
            GetCurrentProcess(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
        .unwrap();
        let ticks = |time: windows::Win32::Foundation::FILETIME| {
            (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
        };
        println!("sample cycle={cycle} threads={threads} handles={handles} private_bytes={} working_set={} cpu_100ns={}", memory.PrivateUsage, memory.WorkingSetSize, ticks(kernel) + ticks(user));
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let value = |key: &str| args.windows(2).find(|p| p[0] == key).map(|p| p[1].clone());
    let cycles = value("--cycles")
        .map(|s| s.parse::<usize>().unwrap())
        .unwrap_or(100);
    let rounds = value("--rounds")
        .map(|s| s.parse::<usize>().unwrap())
        .unwrap_or(1);
    assert!(cycles > 0 && rounds > 0);
    let root = value("--out").map(PathBuf::from).unwrap_or_else(|| {
        std::env::temp_dir().join(format!("drcom-smoke-{}", std::process::id()))
    });
    assert!(!root.exists(), "specify a new isolated output directory");
    sample(0);
    // Keep the host alive across rounds to distinguish one-time initialization
    // from accumulating resources on repeated fault paths.
    for round in 1..=rounds {
        let dir = if rounds == 1 {
            root.clone()
        } else {
            println!("round={round}/{rounds}");
            root.join(format!("round-{round}"))
        };
        drcom_core::offline::smoke(&dir, cycles, round, sample);
    }
    println!("evidence={}", root.display());
}
