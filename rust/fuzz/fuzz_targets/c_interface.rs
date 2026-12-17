//! The C interface (rust/c): the entry points that take lengths, pointers, codes and text, driven the way a foreign caller may drive them.
//! The input is a program: a few bytes choose the index and the settings, the rest are operations (add, delete, search, seal, merge,
//! compact, save, load) with lengths and codes that may be wrong, and null pointers where the contract allows them or answers
//! `TV_ERR_NULL`. A call may fail with a code; it must not panic past the boundary (`TV_ERR_PANIC`), abort, or touch memory it was not given.
#![no_main]

use std::ffi::{CString, c_char};
use std::ptr::{null, null_mut};

use libfuzzer_sys::fuzz_target;
use tiervec_c::*;

struct Cur<'a>(&'a [u8]);

impl Cur<'_> {
    fn u8(&mut self) -> u8 {
        match self.0.split_first() {
            Some((b, rest)) => {
                self.0 = rest;
                *b
            }
            None => 0,
        }
    }
    fn i32(&mut self) -> i32 {
        i32::from_le_bytes([self.u8(), self.u8(), self.u8(), self.u8()])
    }
    fn f32(&mut self) -> f32 {
        // mostly small finite values, sometimes any bit pattern (NaN, infinity, subnormals)
        let b = self.u8();
        if b % 8 == 0 {
            f32::from_bits(self.i32() as u32)
        } else {
            (self.u8() as i8) as f32 / 16.0
        }
    }
    fn i64(&mut self) -> i64 {
        (self.u8() as i8) as i64
    }
    fn bytes(&mut self, n: usize) -> &[u8] {
        let n = n.min(self.0.len());
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        a
    }
    fn vec(&mut self, n: usize) -> Vec<f32> {
        (0..n).map(|_| self.f32()).collect()
    }
}

fn cstr(b: &[u8]) -> CString {
    CString::new(b.iter().copied().filter(|&c| c != 0).collect::<Vec<u8>>()).unwrap()
}

fn scratch_path(tag: &str) -> CString {
    let p = std::env::temp_dir().join(format!("tv-fuzz-c-{}-{tag}", std::process::id()));
    CString::new(p.to_str().unwrap()).unwrap()
}

unsafe extern "C" fn allow_even(_: *mut std::ffi::c_void, id: i64) -> bool {
    id % 2 == 0
}

fn ok_code(rc: i32) {
    assert_ne!(rc, TV_ERR_PANIC, "a panic crossed into the C boundary");
}

fuzz_target!(|data: &[u8]| {
    let mut c = Cur(data);
    let kind = c.u8() % 3;
    let dim = 1 + (c.u8() as usize % 24);
    // codes are small, with an occasional out-of-range value
    let metric = if c.u8() % 16 == 0 {
        c.i32()
    } else {
        (c.u8() % 3) as i32
    };
    let quant = if c.u8() % 16 == 0 {
        c.i32()
    } else {
        (c.u8() % 3) as i32
    };
    let filter = TvFilter {
        allow: Some(allow_even),
        ctx: null_mut(),
    };
    // a config of a tier is raw text, as a host passes it
    let cfg_len = (c.u8() % 64) as usize;
    let cfg = cstr(c.bytes(cfg_len));
    let cfg_p: *const c_char = if cfg_len == 0 { null() } else { cfg.as_ptr() };

    unsafe {
        match kind {
            0 => {
                let mut h: *mut TvFlat = null_mut();
                let rc = tv_flat_new(
                    dim,
                    metric,
                    quant,
                    c.u8() as usize % 12,
                    (c.u8() % 5) as i32,
                    &mut h,
                );
                ok_code(rc);
                if rc != TV_OK {
                    return;
                }
                let path = scratch_path("flat");
                while !c.0.is_empty() {
                    match c.u8() % 7 {
                        0 | 1 => {
                            // a vector of the right length most of the time
                            let len = if c.u8() % 8 == 0 {
                                c.u8() as usize % 40
                            } else {
                                dim
                            };
                            let v = c.vec(len);
                            ok_code(tv_flat_add(h, c.i64(), v.as_ptr(), len));
                        }
                        2 => {
                            let mut was = false;
                            ok_code(tv_flat_delete(h, c.i64(), &mut was));
                        }
                        3 => {
                            let len = if c.u8() % 8 == 0 {
                                c.u8() as usize % 40
                            } else {
                                dim
                            };
                            let q = c.vec(len);
                            let k = c.u8() as usize % 12;
                            let mut ids = vec![0i64; k.max(1)];
                            let mut sc = vec![0f32; k.max(1)];
                            let mut n = 0usize;
                            let f = if c.u8() % 2 == 0 {
                                &filter as *const TvFilter
                            } else {
                                null()
                            };
                            let qp = if c.u8() % 16 == 0 { null() } else { q.as_ptr() };
                            ok_code(tv_flat_search(
                                h,
                                qp,
                                len,
                                k,
                                f,
                                ids.as_mut_ptr(),
                                sc.as_mut_ptr(),
                                &mut n,
                            ));
                            assert!(n <= k);
                        }
                        4 => ok_code(tv_flat_compact(h)),
                        5 => {
                            ok_code(tv_flat_save(h, path.as_ptr()));
                            let mut g: *mut TvFlat = null_mut();
                            let rc = tv_flat_load(path.as_ptr(), &mut g);
                            ok_code(rc);
                            if rc == TV_OK {
                                tv_flat_free(g);
                            }
                        }
                        _ => {
                            ok_code(tv_flat_add(null_mut(), 1, null(), 0));
                            let _ = tv_flat_size(null());
                        }
                    }
                }
                let _ = std::fs::remove_file(path.to_str().unwrap());
                tv_flat_free(h);
            }
            1 => {
                let mut h: *mut TvIvf = null_mut();
                let rc = tv_ivf_new(
                    dim,
                    metric,
                    quant,
                    c.u8() as usize % 6,
                    c.u8() as usize % 6,
                    c.u8() as usize % 40,
                    c.u8() as usize % 8,
                    c.u8() as usize % 4,
                    c.i64(),
                    c.u8() as usize % 3,
                    &mut h,
                );
                ok_code(rc);
                if rc != TV_OK {
                    return;
                }
                while !c.0.is_empty() {
                    match c.u8() % 6 {
                        0 | 1 => {
                            let len = if c.u8() % 8 == 0 {
                                c.u8() as usize % 40
                            } else {
                                dim
                            };
                            let v = c.vec(len);
                            ok_code(tv_ivf_add(h, c.i64(), v.as_ptr(), len));
                        }
                        2 => {
                            let mut was = false;
                            ok_code(tv_ivf_delete(h, c.i64(), &mut was));
                        }
                        3 => {
                            let len = if c.u8() % 8 == 0 {
                                c.u8() as usize % 40
                            } else {
                                dim
                            };
                            let q = c.vec(len);
                            let k = c.u8() as usize % 12;
                            let mut ids = vec![0i64; k.max(1)];
                            let mut sc = vec![0f32; k.max(1)];
                            let mut n = 0usize;
                            ok_code(tv_ivf_search(
                                h,
                                q.as_ptr(),
                                len,
                                k,
                                c.u8() as usize % 6,
                                &filter,
                                ids.as_mut_ptr(),
                                sc.as_mut_ptr(),
                                &mut n,
                            ));
                            assert!(n <= k);
                        }
                        4 => ok_code(tv_ivf_retrain(h)),
                        _ => ok_code(tv_ivf_compact(h)),
                    }
                }
                tv_ivf_free(h);
            }
            _ => {
                let mut h: *mut TvTier = null_mut();
                let rc = tv_tier_create(dim, metric, cfg_p, &mut h);
                ok_code(rc);
                if rc != TV_OK {
                    // the same text on the open path, against a directory that has no manifest
                    let dir = scratch_path("empty");
                    let _ = std::fs::create_dir_all(dir.to_str().unwrap());
                    let mut t: *mut TvTier = null_mut();
                    ok_code(tv_tier_open(dir.as_ptr(), cfg_p, &mut t));
                    tv_tier_free(t);
                    let _ = std::fs::remove_dir_all(dir.to_str().unwrap());
                    return;
                }
                let dir = scratch_path("tier");
                while !c.0.is_empty() {
                    match c.u8() % 8 {
                        0 | 1 => {
                            let len = if c.u8() % 8 == 0 {
                                c.u8() as usize % 40
                            } else {
                                dim
                            };
                            let v = c.vec(len);
                            ok_code(tv_tier_add(h, c.i64(), v.as_ptr(), len));
                        }
                        2 => {
                            let mut was = false;
                            ok_code(tv_tier_delete(h, c.i64(), &mut was));
                        }
                        3 => {
                            let len = if c.u8() % 8 == 0 {
                                c.u8() as usize % 40
                            } else {
                                dim
                            };
                            let q = c.vec(len);
                            let k = c.u8() as usize % 12;
                            let mut ids = vec![0i64; k.max(1)];
                            let mut sc = vec![0f32; k.max(1)];
                            let mut n = 0usize;
                            let f = if c.u8() % 2 == 0 {
                                &filter as *const TvFilter
                            } else {
                                null()
                            };
                            ok_code(tv_tier_search(
                                h,
                                q.as_ptr(),
                                len,
                                k,
                                c.u8() as usize % 40,
                                f,
                                ids.as_mut_ptr(),
                                sc.as_mut_ptr(),
                                &mut n,
                            ));
                            assert!(n <= k);
                        }
                        4 => ok_code(tv_tier_seal_now(h, null_mut())),
                        5 => ok_code(tv_tier_merge_now(h, null_mut())),
                        6 => ok_code(tv_tier_checkpoint(h, dir.as_ptr())),
                        _ => {
                            let _ = tv_tier_len(h);
                            let _ = tv_tier_segment_count(h);
                        }
                    }
                }
                ok_code(tv_tier_close(h));
                // reopen what a checkpoint wrote, if there was one
                let mut t: *mut TvTier = null_mut();
                let rc = tv_tier_open(dir.as_ptr(), null(), &mut t);
                ok_code(rc);
                if rc == TV_OK {
                    tv_tier_free(t);
                }
                tv_tier_free(h);
                let _ = std::fs::remove_dir_all(dir.to_str().unwrap());
            }
        }
    }
});
