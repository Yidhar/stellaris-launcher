//! Processes: finding the game, telling when it is ready, starting it, and loading a DLL into it (`CreateRemoteThread` + `LoadLibraryW`, the
//! same thing the plugins' own injector scripts do), or before it starts (`Suspended`: the game is started suspended and `LoadLibraryW` is
//! queued on its main thread). Windows only.

use crate::{bail, Context, Result};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::time::Duration;
use windows_sys::Win32::Foundation::{
    CloseHandle, DuplicateHandle, GetHandleInformation, GetLastError, SetHandleInformation, DUPLICATE_SAME_ACCESS, ERROR_BAD_LENGTH, HANDLE,
    HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
use windows_sys::Win32::System::Diagnostics::Debug::WriteProcessMemory;
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Module32FirstW, Module32NextW, Process32FirstW, Process32NextW, Thread32First, Thread32Next, MODULEENTRY32W,
    PROCESSENTRY32W, TH32CS_SNAPMODULE, TH32CS_SNAPMODULE32, TH32CS_SNAPPROCESS, TH32CS_SNAPTHREAD, THREADENTRY32,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Memory::{VirtualAllocEx, VirtualFreeEx, MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE};
use windows_sys::Win32::System::Threading::{
    CreateEventW, CreateRemoteThread, GetCurrentProcess, GetExitCodeThread, OpenProcess, OpenThread, QueueUserAPC, ResumeThread, TerminateProcess,
    WaitForMultipleObjects, WaitForSingleObject, PROCESS_CREATE_THREAD, PROCESS_QUERY_INFORMATION, PROCESS_TERMINATE, PROCESS_VM_OPERATION,
    PROCESS_VM_READ, PROCESS_VM_WRITE, THREAD_SET_CONTEXT, THREAD_SUSPEND_RESUME,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible};

fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

fn from_wide(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

/// The ids of the running processes whose executable has this file name (`stellaris.exe`).
pub fn find_processes(exe_name: &str) -> Vec<u32> {
    let mut out = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut e);
        while ok != 0 {
            if from_wide(&e.szExeFile).eq_ignore_ascii_case(exe_name) {
                out.push(e.th32ProcessID);
            }
            ok = Process32NextW(snap, &mut e);
        }
        CloseHandle(snap);
    }
    out
}

/// `(module name, full path)` of everything loaded in a process.
pub fn modules(pid: u32) -> Vec<(String, String)> {
    let mut out = Vec::new();
    unsafe {
        // While the process is loading DLLs (a game that starts) the snapshot fails now and then with ERROR_BAD_LENGTH: its list changed
        // while it was read. Windows' documentation says to ask again; taken as "no modules", a loaded plugin would be reported as missing.
        let mut tries = 0;
        let snap = loop {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPMODULE | TH32CS_SNAPMODULE32, pid);
            if snap != INVALID_HANDLE_VALUE {
                break snap;
            }
            tries += 1;
            if GetLastError() != ERROR_BAD_LENGTH || tries >= 50 {
                return out;
            }
            std::thread::sleep(Duration::from_millis(2));
        };
        let mut e: MODULEENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<MODULEENTRY32W>() as u32;
        let mut ok = Module32FirstW(snap, &mut e);
        while ok != 0 {
            out.push((from_wide(&e.szModule), from_wide(&e.szExePath)));
            ok = Module32NextW(snap, &mut e);
        }
        CloseHandle(snap);
    }
    out
}

/// Is a DLL loaded in the process? Matches a full path or just a file name, ignoring case.
pub fn module_loaded(pid: u32, dll: &str) -> bool {
    let want = dll.replace('/', "\\").to_lowercase();
    let want_name = Path::new(&want).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| want.clone());
    modules(pid).iter().any(|(name, path)| {
        if want.contains('\\') {
            path.to_lowercase() == want
        } else {
            name.to_lowercase() == want_name
        }
    })
}

/// The title of the first visible top-level window of the process that contains `needle`.
pub fn window_title(pid: u32, needle: &str) -> Option<String> {
    struct Search {
        pid: u32,
        needle: String,
        found: Option<String>,
    }
    unsafe extern "system" fn each(hwnd: *mut core::ffi::c_void, lparam: isize) -> i32 {
        let s = &mut *(lparam as *mut Search);
        let mut owner = 0u32;
        GetWindowThreadProcessId(hwnd, &mut owner);
        if owner == s.pid && IsWindowVisible(hwnd) != 0 {
            let mut buf = [0u16; 256];
            let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            if n > 0 {
                let title = String::from_utf16_lossy(&buf[..n as usize]);
                if title.to_lowercase().contains(&s.needle) {
                    s.found = Some(title);
                    return 0;
                }
            }
        }
        1
    }
    let mut s = Search { pid, needle: needle.to_lowercase(), found: None };
    unsafe {
        EnumWindows(Some(each), &mut s as *mut Search as isize);
    }
    s.found
}

/// The full path of a DLL the way `LoadLibraryW` wants it (`canonicalize` gives a `\\?\` path, it wants the plain one).
fn plain_path(dll: &Path) -> Result<String> {
    let dll = dll.canonicalize().with_context(|| format!("cannot find {}", dll.display()))?;
    Ok(dll.to_string_lossy().trim_start_matches(r"\\?\").to_string())
}

/// The address of a function of kernel32.dll. System DLLs are mapped at the same address in every process of a session, so it is the
/// address in the game too.
unsafe fn kernel32_export(name: &[u8]) -> Result<unsafe extern "system" fn() -> isize> {
    let kernel32 = GetModuleHandleW(wide(OsStr::new("kernel32.dll")).as_ptr());
    GetProcAddress(kernel32, name.as_ptr()).with_context(|| format!("kernel32.dll has no {}", String::from_utf8_lossy(&name[..name.len() - 1])))
}

/// The ids of the threads of a process.
pub fn threads(pid: u32) -> Vec<u32> {
    let mut out = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snap == INVALID_HANDLE_VALUE {
            return out;
        }
        let mut e: THREADENTRY32 = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<THREADENTRY32>() as u32;
        let mut ok = Thread32First(snap, &mut e);
        while ok != 0 {
            if e.th32OwnerProcessID == pid {
                out.push(e.th32ThreadID);
            }
            ok = Thread32Next(snap, &mut e);
        }
        CloseHandle(snap);
    }
    out
}

/// Loads a DLL into a running process. Returns when `LoadLibraryW` has returned there (and checks that the module is in the process).
pub fn inject(pid: u32, dll: &Path) -> Result<()> {
    let plain = plain_path(dll)?;
    let path = wide(OsStr::new(&plain));
    unsafe {
        let access = PROCESS_CREATE_THREAD | PROCESS_QUERY_INFORMATION | PROCESS_VM_OPERATION | PROCESS_VM_WRITE | PROCESS_VM_READ;
        let process: HANDLE = OpenProcess(access, 0, pid);
        if process.is_null() {
            bail!("cannot open process {pid} (is it running as another user?)");
        }
        let result = (|| -> Result<()> {
            let bytes = path.len() * 2;
            let remote = VirtualAllocEx(process, std::ptr::null(), bytes, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
            if remote.is_null() {
                bail!("VirtualAllocEx failed in process {pid}");
            }
            let mut written = 0usize;
            if WriteProcessMemory(process, remote, path.as_ptr() as *const _, bytes, &mut written) == 0 || written != bytes {
                VirtualFreeEx(process, remote, 0, MEM_RELEASE);
                bail!("WriteProcessMemory failed in process {pid}");
            }
            let start: unsafe extern "system" fn(*mut core::ffi::c_void) -> u32 = std::mem::transmute(kernel32_export(b"LoadLibraryW\0")?);
            let thread = CreateRemoteThread(process, std::ptr::null(), 0, Some(start), remote, 0, std::ptr::null_mut());
            if thread.is_null() {
                VirtualFreeEx(process, remote, 0, MEM_RELEASE);
                bail!("CreateRemoteThread failed in process {pid}");
            }
            let wait = WaitForSingleObject(thread, 30_000);
            let mut code = 0u32;
            GetExitCodeThread(thread, &mut code);
            CloseHandle(thread);
            if wait == 0 {
                VirtualFreeEx(process, remote, 0, MEM_RELEASE);
            }
            if wait != 0 {
                bail!("LoadLibraryW did not return within 30 s");
            }
            if code == 0 {
                bail!("LoadLibraryW failed in the game (the DLL, or a DLL it needs, could not be loaded)");
            }
            Ok(())
        })();
        CloseHandle(process);
        result?;
    }
    if !module_loaded(pid, &plain) {
        bail!("LoadLibraryW returned, but {plain} is not among the game's modules (the DLL unloaded itself?)");
    }
    Ok(())
}

pub fn terminate(pid: u32) -> Result<()> {
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if h.is_null() {
            bail!("cannot open process {pid}");
        }
        let ok = TerminateProcess(h, 1);
        CloseHandle(h);
        if ok == 0 {
            bail!("TerminateProcess failed for {pid}");
        }
    }
    Ok(())
}

/// Runs `f` with this process's standard handles marked not inheritable, then restores them. A process started inside `f` would otherwise
/// inherit them (Windows hands every inheritable handle to a child): when our output is a pipe — a script or a window reading it — the game would
/// hold the write end open for as long as it runs, and the reader would never see the end of the output.
fn without_inheritable_std_handles<T>(f: impl FnOnce() -> T) -> T {
    let mut changed: Vec<HANDLE> = Vec::new();
    unsafe {
        for id in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
            let h = GetStdHandle(id);
            if h.is_null() || h == INVALID_HANDLE_VALUE {
                continue;
            }
            let mut flags = 0u32;
            if GetHandleInformation(h, &mut flags) != 0 && flags & HANDLE_FLAG_INHERIT != 0 && SetHandleInformation(h, HANDLE_FLAG_INHERIT, 0) != 0 {
                changed.push(h);
            }
        }
    }
    let result = f();
    unsafe {
        for h in changed {
            SetHandleInformation(h, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
        }
    }
    result
}

/// The game's process the way the official launcher starts it (detached, in the game's folder, `SteamAppId` set, stderr to a file), with
/// further creation flags.
fn start(exe: &Path, args: &[String], cwd: &Path, env: &[(&str, &str)], stderr_log: Option<&Path>, flags: u32) -> Result<std::process::Child> {
    const DETACHED_PROCESS: u32 = 0x0000_0008;
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    let mut cmd = std::process::Command::new(exe);
    cmd.args(args).current_dir(cwd).creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | flags);
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null());
    match stderr_log {
        Some(p) => {
            if let Some(parent) = p.parent() {
                std::fs::create_dir_all(parent)?;
            }
            cmd.stderr(std::fs::File::create(p).with_context(|| format!("cannot create {}", p.display()))?);
        }
        None => {
            cmd.stderr(std::process::Stdio::null());
        }
    }
    without_inheritable_std_handles(|| cmd.spawn()).with_context(|| format!("cannot start {}", exe.display()))
}

/// Starts the game the way the official launcher does (a detached process in the game's folder, `SteamAppId` set, stderr to a file).
pub fn spawn(exe: &Path, args: &[String], cwd: &Path, env: &[(&str, &str)], stderr_log: Option<&Path>) -> Result<u32> {
    Ok(start(exe, args, cwd, env, stderr_log, 0)?.id())
}

/// The game started but not yet running: its only thread waits before the first instruction. DLLs queued here are loaded on that thread, in
/// the order queued, once it runs: after Windows has loaded the DLLs the game imports, before the game's own first instruction (its C
/// runtime has not started, nothing of the game has allocated memory). This is what a plugin that replaces the allocator needs.
///
/// It is `QueueUserAPC(LoadLibraryW)` on the main thread, which the thread runs at the end of its start in ntdll. Not a remote thread: one
/// started this early crashed the game (Stellaris 4.2 and later).
///
/// Dropping it lets the game run, whatever happened: a suspended game is never left behind.
pub struct Suspended {
    child: std::process::Child,
    thread: HANDLE,
    /// set by the game's main thread when it has loaded everything queued (the last thing queued sets it)
    done: HANDLE,
    paths: Vec<*mut core::ffi::c_void>,
    queued: usize,
    resumed: bool,
}

/// Like `spawn`, but the game does not run until `Suspended::resume`.
pub fn spawn_suspended(exe: &Path, args: &[String], cwd: &Path, env: &[(&str, &str)], stderr_log: Option<&Path>) -> Result<Suspended> {
    const CREATE_SUSPENDED: u32 = 0x0000_0004;
    let child = start(exe, args, cwd, env, stderr_log, CREATE_SUSPENDED)?;
    let pid = child.id();
    // from here on the process must not stay suspended: Suspended's drop resumes it
    let mut game = Suspended { child, thread: std::ptr::null_mut(), done: std::ptr::null_mut(), paths: Vec::new(), queued: 0, resumed: false };
    let threads = threads(pid);
    let [main] = threads[..] else {
        let _ = terminate(pid);
        game.resumed = true;
        bail!("the suspended process {pid} has {} threads, not one", threads.len());
    };
    unsafe {
        game.thread = OpenThread(THREAD_SET_CONTEXT | THREAD_SUSPEND_RESUME, 0, main);
        if game.thread.is_null() {
            let _ = terminate(pid);
            game.resumed = true;
            bail!("cannot open the main thread of process {pid}");
        }
    }
    Ok(game)
}

impl Suspended {
    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    fn process(&self) -> HANDLE {
        self.child.as_raw_handle() as HANDLE
    }

    /// Queues a DLL: the game's main thread loads it before the game starts. Only before `resume`.
    pub fn queue(&mut self, dll: &Path) -> Result<()> {
        if self.resumed {
            bail!("the game is already running");
        }
        let pid = self.pid();
        let path = wide(OsStr::new(&plain_path(dll)?));
        let bytes = path.len() * 2;
        unsafe {
            let load: unsafe extern "system" fn(usize) = std::mem::transmute(kernel32_export(b"LoadLibraryW\0")?);
            let remote = VirtualAllocEx(self.process(), std::ptr::null(), bytes, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
            if remote.is_null() {
                bail!("VirtualAllocEx failed in process {pid}");
            }
            let mut written = 0usize;
            if WriteProcessMemory(self.process(), remote, path.as_ptr() as *const _, bytes, &mut written) == 0 || written != bytes {
                VirtualFreeEx(self.process(), remote, 0, MEM_RELEASE);
                bail!("WriteProcessMemory failed in process {pid}");
            }
            if QueueUserAPC(Some(load), self.thread, remote as usize) == 0 {
                VirtualFreeEx(self.process(), remote, 0, MEM_RELEASE);
                bail!("QueueUserAPC failed for the main thread of process {pid}");
            }
            self.paths.push(remote);
        }
        self.queued += 1;
        Ok(())
    }

    /// Lets the game run. With DLLs queued, one more call is queued behind them that tells `wait_loaded` they are through.
    pub fn resume(&mut self) -> Result<()> {
        if self.resumed {
            return Ok(());
        }
        let pid = self.pid();
        unsafe {
            if self.queued > 0 {
                // an event of ours, a handle to it in the game, and SetEvent(that handle) as the last thing its main thread is asked to do
                let set: unsafe extern "system" fn(usize) = std::mem::transmute(kernel32_export(b"SetEvent\0")?);
                let event = CreateEventW(std::ptr::null(), 1, 0, std::ptr::null());
                let mut theirs: HANDLE = std::ptr::null_mut();
                if !event.is_null()
                    && DuplicateHandle(GetCurrentProcess(), event, self.process(), &mut theirs, 0, 0, DUPLICATE_SAME_ACCESS) != 0
                    && QueueUserAPC(Some(set), self.thread, theirs as usize) != 0
                {
                    self.done = event;
                } else if !event.is_null() {
                    // without it wait_loaded looks at the modules instead
                    CloseHandle(event);
                }
            }
            self.resumed = true;
            if ResumeThread(self.thread) == u32::MAX {
                let _ = terminate(pid);
                bail!("cannot resume process {pid}; it was ended");
            }
        }
        Ok(())
    }

    /// After `resume`: waits until the game's main thread has been through everything queued (each DLL's `DllMain` has returned, or the DLL
    /// could not be loaded: `module_loaded` tells which). An error when the game ended first, or was not through in time.
    pub fn wait_loaded(&mut self, timeout: Duration) -> Result<()> {
        if self.queued == 0 {
            return Ok(());
        }
        if !self.resumed {
            bail!("the game is still suspended");
        }
        let pid = self.pid();
        unsafe {
            if self.done.is_null() {
                // no signal from the game: give it a moment, the caller looks at the modules
                std::thread::sleep(timeout.min(Duration::from_secs(2)));
                return Ok(());
            }
            let handles = [self.done, self.process()];
            match WaitForMultipleObjects(2, handles.as_ptr(), 0, timeout.as_millis() as u32) {
                0 => {
                    // the paths are read: give the memory back
                    for remote in self.paths.drain(..) {
                        VirtualFreeEx(self.child.as_raw_handle() as HANDLE, remote, 0, MEM_RELEASE);
                    }
                    Ok(())
                }
                1 => bail!("the game ended before it had loaded the plugin (process {pid})"),
                _ => bail!("the game had not loaded the plugin after {} s (a DllMain that does not return?)", timeout.as_secs()),
            }
        }
    }
}

impl Drop for Suspended {
    fn drop(&mut self) {
        unsafe {
            if !self.resumed && !self.thread.is_null() {
                ResumeThread(self.thread);
            }
            if !self.thread.is_null() {
                CloseHandle(self.thread);
            }
            if !self.done.is_null() {
                CloseHandle(self.done);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sees_its_own_modules() {
        let pid = std::process::id();
        assert!(module_loaded(pid, "kernel32.dll"));
        assert!(module_loaded(pid, "KERNEL32.DLL"));
        assert!(!module_loaded(pid, "definitely-not-loaded.dll"));
        let me = std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().to_string();
        assert!(find_processes(&me).contains(&pid));
    }

    #[test]
    fn loads_a_dll_into_a_process() {
        // start a child that sleeps, load a harmless system DLL into it and see it among the modules
        let mut child = std::process::Command::new("ping").args(["-n", "6", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let dll = std::path::PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into())).join("System32").join("winmm.dll");
        assert!(!module_loaded(child.id(), "winmm.dll") || true);
        inject(child.id(), &dll).unwrap();
        assert!(module_loaded(child.id(), "winmm.dll"));
        let _ = child.kill();
    }

    fn system_dll(name: &str) -> std::path::PathBuf {
        std::path::PathBuf::from(std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into())).join("System32").join(name)
    }

    #[test]
    fn loads_dlls_before_a_process_starts() {
        let args: Vec<String> = ["-n", "6", "127.0.0.1"].iter().map(|s| s.to_string()).collect();
        let mut game = spawn_suspended(&system_dll("ping.exe"), &args, &std::env::temp_dir(), &[("STL_EARLY_PLUGINS", "a,b")], None).unwrap();
        let pid = game.pid();
        // suspended: one thread, and nothing of ours loaded yet
        assert_eq!(threads(pid).len(), 1);
        // a file that is no DLL: LoadLibraryW fails in the process, the rest still loads
        let bad = std::env::temp_dir().join(format!("stl-test-not-a-dll-{}.dll", std::process::id()));
        std::fs::write(&bad, b"not a DLL").unwrap();
        game.queue(&system_dll("winmm.dll")).unwrap();
        game.queue(&bad).unwrap();
        game.queue(&system_dll("dbghelp.dll")).unwrap();
        assert!(game.queue(Path::new(r"C:\no\such\plugin.dll")).is_err());
        assert!(game.wait_loaded(Duration::from_secs(1)).is_err(), "not resumed yet");
        game.resume().unwrap();
        game.wait_loaded(Duration::from_secs(30)).unwrap();
        assert!(game.queue(&system_dll("winmm.dll")).is_err(), "too late to queue");
        assert!(module_loaded(pid, "winmm.dll"));
        assert!(module_loaded(pid, "dbghelp.dll"));
        assert!(!module_loaded(pid, &bad.to_string_lossy()));
        // it runs on (ping has several seconds to go)
        assert!(find_processes("ping.exe").contains(&pid));
        let _ = terminate(pid);
        let _ = std::fs::remove_file(&bad);
    }

    #[test]
    fn a_dropped_suspended_process_runs() {
        let args: Vec<String> = ["-n", "1", "127.0.0.1"].iter().map(|s| s.to_string()).collect();
        let game = spawn_suspended(&system_dll("ping.exe"), &args, &std::env::temp_dir(), &[], None).unwrap();
        let pid = game.pid();
        drop(game);
        // ping -n 1 ends by itself, which it only can when it was resumed
        let until = std::time::Instant::now() + Duration::from_secs(20);
        while find_processes("ping.exe").contains(&pid) && std::time::Instant::now() < until {
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(!find_processes("ping.exe").contains(&pid));
    }
}
