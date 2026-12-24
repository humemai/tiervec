//! The experiment of issue #746: does the recall of a segment's rows, each left out of its own walk, predict the recall of real queries?
//!
//! `cargo run --release --features sqlite-bundled --example effort746 -- BASE N QUERIES NQ METRIC EXTERNAL THREADS`
//! BASE and QUERIES are `.bin` files (u32 rows, u32 dim, then f32) or `.npy` (float32, 2-D); METRIC is `cosine` or `l2`; EXTERNAL is 0 or 1
//! (1 keeps the vectors out of the segment and rescores from the build's rows, as the SQLite adapter does). One JSON line goes to stdout.

use std::io::{Read, Seek, SeekFrom};
use tiervec::{Metric, probe};

fn read(path: &str, rows: usize) -> (usize, Vec<f32>) {
    let mut f = std::fs::File::open(path).expect("open");
    let mut head = [0u8; 10];
    f.read_exact(&mut head).expect("head");
    let (offset, dim, total) = if &head[..6] == b"\x93NUMPY" {
        let hlen = u16::from_le_bytes([head[8], head[9]]) as u64;
        let mut h = vec![0u8; hlen as usize];
        f.read_exact(&mut h).expect("npy header");
        let text = String::from_utf8_lossy(&h).to_string();
        assert!(
            head[6] == 1,
            "{path}: only .npy version 1 is read (this file is version {}.{})",
            head[6],
            head[7]
        );
        assert!(
            text.contains("'descr': '<f4'"),
            "{path}: only little-endian float32 ('<f4') is read; header: {text}"
        );
        assert!(
            text.contains("'fortran_order': False"),
            "{path}: only C order is read (fortran_order must be False); header: {text}"
        );
        let shape = text
            .split("'shape': (")
            .nth(1)
            .expect("shape")
            .split(')')
            .next()
            .expect("shape");
        let mut it = shape
            .split(',')
            .map(|x| x.trim().parse::<usize>().expect("number"));
        let (n, d) = (it.next().expect("n"), it.next().expect("d"));
        (10 + hlen, d, n)
    } else {
        let n = u32::from_le_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let d = u32::from_le_bytes([head[4], head[5], head[6], head[7]]) as usize;
        (8, d, n)
    };
    let n = rows.min(total);
    f.seek(SeekFrom::Start(offset)).expect("seek");
    let mut bytes = vec![0u8; n * dim * 4];
    f.read_exact(&mut bytes).expect("read rows");
    let v = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    (dim, v)
}

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (base, n, qpath, nq) = (
        &a[1],
        a[2].parse::<usize>().expect("n"),
        &a[3],
        a[4].parse::<usize>().expect("nq"),
    );
    let metric = match a[5].as_str() {
        "cosine" => Metric::Cosine,
        "l2" => Metric::L2,
        m => panic!("metric {m}"),
    };
    let external = a[6] == "1";
    let threads: usize = a[7].parse().expect("threads");
    let (dim, vectors) = read(base, n);
    let (qdim, queries) = read(qpath, nq);
    assert_eq!(dim, qdim);
    let p = probe(dim, metric, &vectors, &queries, threads, external).expect("probe");
    let list = |v: &[(usize, f64)]| {
        v.iter()
            .map(|(e, r)| format!("[{e},{r:.4}]"))
            .collect::<Vec<_>>()
            .join(",")
    };
    println!(
        "{{\"base\":\"{}\",\"rows\":{},\"dim\":{},\"metric\":\"{}\",\"external\":{},\"queries\":{},\"loo\":[{}],\"held\":[{}],\"chosen\":{},\"build_secs\":{:.1},\"measure_secs\":{:.2}}}",
        base.rsplit('/').next().unwrap_or(base),
        vectors.len() / dim,
        dim,
        a[5],
        external,
        queries.len() / dim,
        list(&p.leave_one_out.recalls),
        list(&p.held_out),
        p.chosen_by_rule,
        p.build_secs,
        p.measure_secs
    );
}
