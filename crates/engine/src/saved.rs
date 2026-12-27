//! Storage Analyzer results kept between sessions, one per drive or folder.
//!
//! Each file is a small readable header followed by the compressed result. A file that is damaged,
//! from another version or cut short is treated as if it did not exist. Saved results are only
//! for looking: anything cleaned from one is verified on disk like any other item.

use crate::new_id;
use cleanzo_domain::*;
use cleanzo_platform::path::key;
use cleanzo_platform::{fs, volumes};
use cleanzo_scanner::analysis::Analysis;
use flate2::{Compression, read::DeflateDecoder, write::DeflateEncoder};
use serde::{Deserialize, Serialize};
use std::io::{self, BufReader, Read, Write};
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 8] = b"CLZSCAN1";
const EXT: &str = "scan";
const KEEP: usize = 12;
const MAX_HEADER: u32 = 1 << 20;
const MAX_BODY: u64 = 2 << 30;
/// Never use up the last space of a full drive for convenience data.
const NEEDS_FREE: u64 = 512 << 20;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Meta {
    pub id: String,
    pub root: PathBuf,
    pub volume: u64,
    pub finished_ms: i64,
    pub elapsed_ms: u64,
    pub previous_ms: Option<i64>,
    /// Totals already include every cleanup up to this moment.
    pub current_ms: i64,
    pub bytes: u64,
    pub files: u64,
    pub hash: String,
}

impl Meta {
    pub fn new(data: &Analysis, elapsed_ms: u64) -> io::Result<Self> {
        let now = now_ms();
        Ok(Self {
            id: new_id(),
            root: data.root.clone(),
            volume: fs::info(&data.root)?.volume,
            finished_ms: now,
            elapsed_ms,
            previous_ms: None,
            current_ms: now,
            bytes: data.folders[0].bytes,
            files: data.folders[0].files,
            hash: String::new(),
        })
    }

    pub fn same_place(&self, other: &Self) -> bool {
        self.volume == other.volume && key(&self.root) == key(&other.root)
    }
}

/// Hashes what passes through, so the file is written and checked in one go.
struct Hashed<T>(T, blake3::Hasher);

impl<W: Write> Write for Hashed<W> {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        let n = self.0.write(b)?;
        self.1.update(&b[..n]);
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

pub struct Shelf(PathBuf);

impl Shelf {
    pub fn new(data_dir: &Path) -> Self {
        Self(data_dir.join("scans"))
    }

    fn file(&self, id: &str) -> Option<PathBuf> {
        let valid = id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit());
        valid.then(|| self.0.join(id).with_extension(EXT))
    }

    /// Newest first, with the size of each file.
    pub fn list(&self) -> Vec<(Meta, u64)> {
        let mut out = vec![];
        for e in std::fs::read_dir(&self.0).into_iter().flatten().flatten() {
            let path = e.path();
            let Some(meta) = std::fs::File::open(&path).ok().and_then(|f| header(&mut BufReader::new(f)).ok()) else { continue };
            if self.file(&meta.id).as_ref() == Some(&path) {
                out.push((meta, e.metadata().map_or(0, |m| m.len())));
            }
        }
        out.sort_by_key(|(m, _)| std::cmp::Reverse(m.finished_ms));
        out
    }

    pub fn find(&self, id: &str) -> Option<Meta> {
        header(&mut BufReader::new(std::fs::File::open(self.file(id)?).ok()?)).ok()
    }

    /// Save under `meta.id`, then drop older results of the same place.
    pub fn save(&self, meta: &mut Meta, data: &Analysis) -> io::Result<()> {
        std::fs::create_dir_all(&self.0)?;
        if fs::info(&self.0)?.is_reparse() {
            return Err(io::Error::other("the scans folder is a link"));
        }
        if volumes::space(&self.0)?.1 < NEEDS_FREE {
            return Err(io::Error::other("the drive is almost full"));
        }
        let path = self.file(&meta.id).ok_or_else(|| io::Error::other("malformed ID"))?;
        let body = path.with_extension("body");
        let part = path.with_extension("part");
        let written = self.write(meta, data, &body, &part, &path);
        let _ = std::fs::remove_file(&body);
        if written.is_err() {
            let _ = std::fs::remove_file(&part);
            return written;
        }
        for (i, (m, _)) in self.list().into_iter().enumerate() {
            if m.id != meta.id && (m.same_place(meta) || i >= KEEP) {
                self.remove(&m.id);
            }
        }
        Ok(())
    }

    fn write(&self, meta: &mut Meta, data: &Analysis, body: &Path, part: &Path, path: &Path) -> io::Result<()> {
        let file = std::fs::File::create(body)?;
        let hashed = Hashed(io::BufWriter::new(file), blake3::Hasher::new());
        let z = postcard::to_io(data, DeflateEncoder::new(hashed, Compression::fast())).map_err(io::Error::other)?;
        let mut hashed = z.finish()?;
        hashed.flush()?;
        meta.hash = hashed.1.finalize().to_hex().to_string();
        let head = serde_json::to_vec(meta)?;
        let mut out = std::fs::File::create(part)?;
        out.write_all(MAGIC)?;
        out.write_all(&(head.len() as u32).to_le_bytes())?;
        out.write_all(&head)?;
        io::copy(&mut std::fs::File::open(body)?, &mut out)?;
        out.sync_all()?;
        drop(out);
        // The finished file appears in one step or not at all.
        std::fs::rename(part, path)
    }

    pub fn load(&self, id: &str) -> io::Result<(Meta, Analysis)> {
        let damaged = || io::Error::from(io::ErrorKind::InvalidData);
        let path = self.file(id).ok_or_else(damaged)?;
        let mut f = BufReader::new(std::fs::File::open(&path)?);
        let mut read = || -> io::Result<(Meta, Analysis)> {
            let meta = header(&mut f)?;
            let mut packed = vec![];
            f.read_to_end(&mut packed)?;
            if meta.id != id || blake3::hash(&packed).to_hex().as_str() != meta.hash {
                return Err(damaged());
            }
            let mut raw = vec![];
            DeflateDecoder::new(&packed[..]).take(MAX_BODY).read_to_end(&mut raw)?;
            drop(packed);
            let mut data: Analysis = postcard::from_bytes(&raw).map_err(io::Error::other)?;
            if !data.relink() {
                return Err(damaged());
            }
            Ok((meta, data))
        };
        let read = read();
        if read.is_err() {
            self.remove(id); // useless, and it only wastes space
        }
        read
    }

    pub fn remove(&self, id: &str) {
        if let Some(p) = self.file(id) {
            let _ = std::fs::remove_file(p);
        }
    }

    /// Remove every saved result, including unfinished and unreadable ones.
    pub fn clear(&self) {
        for e in std::fs::read_dir(&self.0).into_iter().flatten().flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == EXT || x == "part" || x == "body") {
                let _ = std::fs::remove_file(p);
            }
        }
    }
}

fn header(f: &mut impl Read) -> io::Result<Meta> {
    let mut start = [0u8; 12];
    f.read_exact(&mut start)?;
    let len = u32::from_le_bytes([start[8], start[9], start[10], start[11]]);
    if &start[..8] != MAGIC || len > MAX_HEADER {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut head = vec![0u8; len as usize];
    f.read_exact(&mut head)?;
    Ok(serde_json::from_slice(&head)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cleanzo_scanner::analysis::analyze;

    fn scan(root: &Path) -> (Meta, Analysis) {
        let a = analyze(root, &JobToken::default()).unwrap();
        (Meta::new(&a, 5).unwrap(), a)
    }

    #[test]
    fn a_saved_scan_comes_back_the_same() {
        let t = tempfile::tempdir().unwrap();
        let from = t.path().join("from");
        std::fs::create_dir_all(from.join(r"a\日本")).unwrap();
        std::fs::write(from.join(r"a\日本\big.mkv"), vec![1; 2 << 20]).unwrap();
        std::fs::write(from.join("small.txt"), "x").unwrap();
        let shelf = Shelf::new(&t.path().join("data"));
        let (mut m, a) = scan(&from);
        shelf.save(&mut m, &a).unwrap();
        let (m2, b) = shelf.load(&m.id).unwrap();
        assert_eq!((m2.bytes, m2.files), ((2 << 20) + 1, 2));
        assert_eq!(a.folders.len(), b.folders.len());
        assert!(a.folders.iter().zip(&b.folders).all(|(x, y)| (x.bytes, &x.children, &x.name) == (y.bytes, &y.children, &y.name)));
        assert_eq!(b.file_path(&b.files[0]), a.file_path(&a.files[0]));
        assert_eq!(b.files[0].identity, a.files[0].identity);

        // A newer scan of the same place replaces the old one.
        let (mut again, a) = scan(&from);
        shelf.save(&mut again, &a).unwrap();
        let ids: Vec<_> = shelf.list().into_iter().map(|(m, _)| m.id).collect();
        assert_eq!(ids, [again.id]);
        assert_eq!(std::fs::read_dir(t.path().join(r"data\scans")).unwrap().count(), 1, "no temporary files stay behind");
    }

    #[test]
    fn damaged_scans_are_ignored_and_removed() {
        let t = tempfile::tempdir().unwrap();
        let shelf = Shelf::new(&t.path().join("data"));
        let (mut m, a) = scan(t.path());
        shelf.save(&mut m, &a).unwrap();
        let file = shelf.file(&m.id).unwrap();
        let mut raw = std::fs::read(&file).unwrap();
        *raw.last_mut().unwrap() ^= 1;
        std::fs::write(&file, &raw).unwrap();
        assert!(shelf.load(&m.id).is_err());
        assert!(!file.exists());
        for bad in [&b"CLZSCAN1\xff\xff\xff\xff"[..], b"", b"CLZSCAN2\0\0\0\0{}"] {
            std::fs::write(&file, bad).unwrap();
            assert!(shelf.list().is_empty());
            assert!(shelf.load(&m.id).is_err());
        }
        assert!(shelf.load(r"..\..\x").is_err());
    }
}
