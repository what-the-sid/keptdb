//! Vector segments: flat, append-only files outside the database.
//!
//! One directory per embedding model, holding three files with one fixed-size
//! record per passage, in the same order:
//!
//! * `ids.bin`     the passage id, 8 bytes;
//! * `scan.bin`    one bit per dimension (the sign), scanned for every query;
//! * `rescore.bin` one signed byte per dimension, read only for the best
//!   candidates of the scan.
//!
//! There is no graph index. A query compares its bits with every record, keeps
//! the closest candidates, and ranks those with the 8-bit vectors.
//!
//! The files are derived data. If the process dies while appending, the next
//! open cuts all three back to the last complete record, and the caller embeds
//! the missing passages again.

use memmap2::Mmap;
use std::collections::BinaryHeap;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub struct VectorIndex {
    dir: PathBuf,
    dim: usize,
    bits: usize, // bytes per scan record
    len: usize,
    ids: Option<Mmap>,
    scan: Option<Mmap>,
    rescore: Option<Mmap>,
}

fn bad(msg: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

impl VectorIndex {
    /// Open or create the segment directory for one embedding model.
    pub fn open(dir: impl AsRef<Path>, model: &str, dim: usize) -> io::Result<VectorIndex> {
        let dir = dir.as_ref().to_path_buf();
        fs::create_dir_all(&dir)?;
        let header = format!("keptdb-vectors 1\nmodel {model}\ndim {dim}\n");
        let meta = dir.join("meta");
        match fs::read_to_string(&meta) {
            Ok(found) if found == header => {}
            Ok(found) => {
                return Err(bad(format!(
                    "vector files in {} were written for a different model or format:\n{found}",
                    dir.display()
                )))
            }
            Err(_) => fs::write(&meta, header)?,
        }
        let mut index = VectorIndex { dir, dim, bits: dim.div_ceil(8), len: 0, ids: None, scan: None, rescore: None };
        index.repair()?;
        index.map()?;
        Ok(index)
    }

    fn sizes(&self) -> [(&'static str, usize); 3] {
        [("ids.bin", 8), ("scan.bin", self.bits), ("rescore.bin", self.dim)]
    }

    /// Cut every file back to the last record that is complete in all three.
    fn repair(&mut self) -> io::Result<()> {
        let mut complete = usize::MAX;
        for (name, size) in self.sizes() {
            let file = OpenOptions::new().create(true).append(true).open(self.dir.join(name))?;
            complete = complete.min(file.metadata()?.len() as usize / size);
        }
        for (name, size) in self.sizes() {
            let file = OpenOptions::new().write(true).open(self.dir.join(name))?;
            if file.metadata()?.len() as usize != complete * size {
                file.set_len((complete * size) as u64)?;
            }
        }
        self.len = complete;
        Ok(())
    }

    fn map(&mut self) -> io::Result<()> {
        let open = |name: &str| -> io::Result<Option<Mmap>> {
            if self.len == 0 {
                return Ok(None);
            }
            // Safety: the files are only appended to, by this index, and are
            // remapped after every append.
            Ok(Some(unsafe { Mmap::map(&File::open(self.dir.join(name))?)? }))
        };
        (self.ids, self.scan, self.rescore) = (open("ids.bin")?, open("scan.bin")?, open("rescore.bin")?);
        Ok(())
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn dim(&self) -> usize {
        self.dim
    }

    /// The id of the last record, or 0 when empty. Records are appended in id order.
    pub fn last_id(&self) -> i64 {
        match &self.ids {
            Some(ids) if self.len > 0 => i64::from_le_bytes(ids[(self.len - 1) * 8..self.len * 8].try_into().unwrap()),
            _ => 0,
        }
    }

    /// Append vectors. Each must have the index's dimension.
    pub fn append(&mut self, records: &[(i64, Vec<f32>)]) -> io::Result<()> {
        if records.is_empty() {
            return Ok(());
        }
        let (mut ids, mut scan, mut rescore) = (Vec::new(), Vec::new(), Vec::new());
        for (id, vector) in records {
            if vector.len() != self.dim {
                return Err(bad(format!("vector has {} dimensions, index has {}", vector.len(), self.dim)));
            }
            ids.extend_from_slice(&id.to_le_bytes());
            scan.extend_from_slice(&to_bits(vector));
            rescore.extend_from_slice(&to_bytes(vector));
        }
        // Drop the maps before the files grow, then write ids last: a record
        // only counts once it is complete in all three files.
        (self.ids, self.scan, self.rescore) = (None, None, None);
        for (name, data) in [("rescore.bin", &rescore), ("scan.bin", &scan), ("ids.bin", &ids)] {
            let mut file = OpenOptions::new().append(true).open(self.dir.join(name))?;
            file.write_all(data)?;
            file.sync_data()?;
        }
        self.len += records.len();
        self.map()
    }

    /// The `k` records most similar to `query`, best first, with a cosine
    /// similarity estimated from the 8-bit vectors. `candidates` is how many
    /// survivors of the bit scan are rescored; more is slower and more exact.
    pub fn search(&self, query: &[f32], k: usize, candidates: usize) -> Vec<(i64, f32)> {
        let (Some(ids), Some(scan), Some(rescore)) = (&self.ids, &self.scan, &self.rescore) else { return vec![] };
        if query.len() != self.dim || k == 0 {
            return vec![];
        }
        let bits = to_bits(query);
        let keep = candidates.max(k);
        let mut heap: BinaryHeap<(u32, usize)> = BinaryHeap::with_capacity(keep + 1);
        for (i, record) in scan.chunks_exact(self.bits).take(self.len).enumerate() {
            let distance = hamming(&bits, record);
            if heap.len() < keep {
                heap.push((distance, i));
            } else if distance < heap.peek().unwrap().0 {
                heap.pop();
                heap.push((distance, i));
            }
        }
        let norm = query.iter().map(|x| x * x).sum::<f32>().sqrt().max(f32::MIN_POSITIVE);
        let mut scored: Vec<(i64, f32)> = heap
            .into_iter()
            .map(|(_, i)| {
                let bytes = &rescore[i * self.dim..(i + 1) * self.dim];
                let (mut dot, mut len) = (0f32, 0f32);
                for (q, b) in query.iter().zip(bytes) {
                    let d = *b as i8 as f32;
                    dot += q * d;
                    len += d * d;
                }
                let id = i64::from_le_bytes(ids[i * 8..(i + 1) * 8].try_into().unwrap());
                (id, dot / (norm * len.sqrt().max(f32::MIN_POSITIVE)))
            })
            .collect();
        scored.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        scored.truncate(k);
        scored
    }
}

/// One bit per dimension: set when the value is positive.
fn to_bits(vector: &[f32]) -> Vec<u8> {
    let mut out = vec![0u8; vector.len().div_ceil(8)];
    for (i, v) in vector.iter().enumerate() {
        if *v > 0.0 {
            out[i / 8] |= 1 << (i % 8);
        }
    }
    out
}

/// One signed byte per dimension, scaled so the largest value uses the full range.
fn to_bytes(vector: &[f32]) -> Vec<u8> {
    let max = vector.iter().fold(0f32, |m, v| m.max(v.abs())).max(f32::MIN_POSITIVE);
    vector.iter().map(|v| (v / max * 127.0).round().clamp(-127.0, 127.0) as i8 as u8).collect()
}

fn hamming(a: &[u8], b: &[u8]) -> u32 {
    let (wa, ra) = a.as_chunks::<8>();
    let (wb, rb) = b.as_chunks::<8>();
    let mut total = 0;
    for (x, y) in wa.iter().zip(wb) {
        total += (u64::from_le_bytes(*x) ^ u64::from_le_bytes(*y)).count_ones();
    }
    for (x, y) in ra.iter().zip(rb) {
        total += (x ^ y).count_ones();
    }
    total
}
