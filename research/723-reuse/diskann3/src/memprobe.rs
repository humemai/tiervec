//! Measurement only (issue #734): a sampler of the anonymous memory of the process next to what glibc's allocator says (`mallinfo2`), and a
//! report at the end with `malloc_info` (per arena) and the memory that `malloc_trim` gives back. Active when `TV_MEMPROBE=<file>` is set;
//! nothing here is used by a claim of a kit. glibc only: other targets compile to nothing.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod imp {
    use std::io::Write;
    use std::sync::Mutex;
    #[repr(C)]
    #[derive(Default, Clone, Copy)]
    struct MallInfo2 {
        arena: usize,
        ordblks: usize,
        smblks: usize,
        hblks: usize,
        hblkhd: usize,
        usmblks: usize,
        fsmblks: usize,
        uordblks: usize,
        fordblks: usize,
        keepcost: usize,
    }
    unsafe extern "C" {
        fn mallinfo2() -> MallInfo2;
        fn malloc_trim(pad: usize) -> i32;
        fn malloc_info(options: i32, fp: *mut std::ffi::c_void) -> i32;
        fn fopen(
            path: *const std::ffi::c_char,
            mode: *const std::ffi::c_char,
        ) -> *mut std::ffi::c_void;
        fn fclose(fp: *mut std::ffi::c_void) -> i32;
    }
    /// the samples are kept in memory and written when the end is reported, so the probe adds no write to the I/O counters of the stream
    static LINES: Mutex<Vec<String>> = Mutex::new(Vec::new());
    fn status(k: &str) -> u64 {
        std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|s| {
                s.lines()
                    .find(|l| l.starts_with(k))
                    .and_then(|l| l.split_whitespace().nth(1)?.parse().ok())
            })
            .unwrap_or(0)
    }
    pub fn start() -> Option<std::thread::JoinHandle<()>> {
        let path = std::env::var("TV_MEMPROBE").ok()?;
        std::fs::File::create(&path).ok()?;
        Some(std::thread::spawn(move || {
            let t0 = std::time::Instant::now();
            let mut peak = 0u64;
            loop {
                let anon = status("RssAnon:");
                let m = unsafe { mallinfo2() };
                let line = format!(
                    "{{\"t\":{:.2},\"anon_kib\":{anon},\"arena\":{},\"inuse\":{},\"free\":{},\"mmapped\":{},\"keepcost\":{},\"heap_total\":{},\"peak\":{}}}",
                    t0.elapsed().as_secs_f64(),
                    m.arena,
                    m.uordblks,
                    m.fordblks,
                    m.hblkhd,
                    m.keepcost,
                    tiervec::heap_total(),
                    (anon > peak) as u8
                );
                LINES.lock().unwrap_or_else(|p| p.into_inner()).push(line);
                peak = peak.max(anon);
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
        }))
    }
    pub fn report(label: &str, trim: bool) -> String {
        if let (true, Ok(p)) = (trim, std::env::var("TV_MEMPROBE"))
            && let Ok(mut f) = std::fs::File::create(p)
        {
            for l in LINES.lock().unwrap_or_else(|p| p.into_inner()).iter() {
                let _ = writeln!(f, "{l}");
            }
        }
        let before = status("RssAnon:");
        let m = unsafe { mallinfo2() };
        let sq = unsafe { rusqlite::ffi::sqlite3_memory_used() };
        if let Ok(p) = std::env::var("TV_MEMPROBE") {
            let c = std::ffi::CString::new(format!("{p}.{label}.malloc_info.xml")).unwrap();
            unsafe {
                let fp = fopen(c.as_ptr(), c"w".as_ptr());
                if !fp.is_null() {
                    malloc_info(0, fp);
                    fclose(fp);
                }
            }
        }
        let t = std::time::Instant::now();
        let r = if trim { unsafe { malloc_trim(0) } } else { -1 };
        let us = t.elapsed().as_micros();
        let after = status("RssAnon:");
        format!(
            "{{\"label\":\"{label}\",\"anon_kib\":{before},\"mall_arena\":{},\"mall_inuse\":{},\"mall_free\":{},\"mall_mmapped\":{},\"mall_keepcost\":{},\"sqlite_memory_used\":{sq},\"trim_ret\":{r},\"trim_us\":{us},\"anon_after_trim_kib\":{after}}}",
            m.arena, m.uordblks, m.fordblks, m.hblkhd, m.keepcost
        )
    }
}
#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
mod imp {
    pub fn start() -> Option<std::thread::JoinHandle<()>> {
        None
    }
    pub fn report(_: &str, _: bool) -> String {
        "null".into()
    }
}
pub use imp::*;
