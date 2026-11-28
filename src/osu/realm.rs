//! A minimal, read-only reader for Realm database files (the format of osu!lazer's `client.realm`).
//!
//! It understands just enough of the Realm Core file format (versions 20–24) to walk a table's rows and read
//! integer, link, string and backlink columns. It never writes, takes no locks and works on an in-memory
//! copy of the file, so it can't disturb a running lazer. Anything it doesn't understand is an error, never
//! a guess.
//!
//! Layout notes (Realm Core, Apache-2.0):
//! - File header: two little-endian u64 top refs, `T-DB`, two file format bytes, a reserved byte and a
//!   flags byte whose bit 0 picks the current top ref. Streaming files have top ref 0 = `u64::MAX` and keep
//!   the real top ref in a 16-byte footer.
//! - Every node is an array with an 8-byte header: `AAAA`, a flags byte (inner B+tree node, has refs,
//!   context flag, width type, width) and a 24-bit big-endian element count.
//! - In arrays with refs, odd values are tagged integers (`v >> 1`) and even values are refs (0 = null).
//! - Group top: [table names, tables, ...]. Table: [spec, _, cluster tree, table key, ..., opposite tables,
//!   opposite columns, ...]. Spec: [column types, names, attributes, _, _, column keys].
//! - Cluster leaf: [row keys (tagged count = compact keys) or key array, one leaf per column (by the column
//!   key's index)]. Cluster inner node: [key offsets or 0, tagged depth, tagged size, children...].

use anyhow::{Context, Result, bail, ensure};
use std::path::Path;

const STREAMING_COOKIE: u64 = 0x3034_1252_37E5_26C8;

/// Column types (Realm `ColumnType`).
pub mod col_type {
    pub const INT: u8 = 0;
    pub const BOOL: u8 = 1;
    pub const STRING: u8 = 2;
    pub const LINK: u8 = 12;
    pub const BACKLINK: u8 = 14;
}

#[derive(Clone, Copy, Debug)]
struct Header {
    has_refs: bool,
    inner: bool,
    context: bool,
    width_type: u8,
    width: usize,
    size: usize,
}

pub struct Realm {
    data: Vec<u8>,
    top: usize,
    pub file_format: u8,
}

#[derive(Clone, Debug)]
pub struct Column {
    pub name: String,
    pub ty: u8,
    /// Position of this column's leaf in a cluster (after the row keys).
    leaf: usize,
    pub key: i64,
    /// For links and backlinks: the other table's key and column key.
    pub target_table: Option<i64>,
    pub target_column: Option<i64>,
}

#[derive(Clone, Debug)]
pub struct Table {
    pub name: String,
    pub key: i64,
    pub columns: Vec<Column>,
    cluster: usize,
}

impl Table {
    pub fn column(&self, name: &str) -> Result<&Column> {
        self.columns.iter().find(|c| c.name == name).with_context(|| format!("{} has no column {name}", self.name))
    }
}

/// One column's values for the rows of a cluster leaf.
#[derive(Clone, Debug)]
pub enum Values {
    Ints(Vec<i64>),
    /// Target object keys (`None` = null link).
    Links(Vec<Option<i64>>),
    Strings(Vec<Option<String>>),
    /// Origin object keys per row.
    Backlinks(Vec<Vec<i64>>),
}

impl Realm {
    pub fn open(path: &Path) -> Result<Self> {
        let data = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        Self::from_bytes(data)
    }

    pub fn from_bytes(data: Vec<u8>) -> Result<Self> {
        ensure!(data.len() >= 24 && &data[16..20] == b"T-DB", "not a Realm file");
        let flags = data[23];
        let file_format = data[20 + (flags & 1) as usize];
        ensure!((20..=24).contains(&file_format), "unsupported Realm file format {file_format}");
        let u64_at = |o: usize| u64::from_le_bytes(data[o..o + 8].try_into().unwrap());
        let mut top = u64_at(if flags & 1 == 1 { 8 } else { 0 });
        if u64_at(0) == u64::MAX {
            ensure!(data.len() >= 40 && u64_at(data.len() - 8) == STREAMING_COOKIE, "bad streaming footer");
            top = u64_at(data.len() - 16);
        }
        let realm = Realm { data, top: top as usize, file_format };
        realm.header(realm.top).context("bad top ref")?;
        Ok(realm)
    }

    fn header(&self, r: usize) -> Result<Header> {
        ensure!(r != 0 && r.is_multiple_of(8) && r + 8 <= self.data.len(), "bad ref {r}");
        let h = &self.data[r..r + 8];
        ensure!(&h[..4] == b"AAAA", "no node at {r}");
        let f = h[4];
        let header = Header {
            inner: f & 0x80 != 0,
            has_refs: f & 0x40 != 0,
            context: f & 0x20 != 0,
            width_type: (f >> 3) & 3,
            width: (1usize << (f & 7)) >> 1,
            size: ((h[5] as usize) << 16) | ((h[6] as usize) << 8) | h[7] as usize,
        };
        let bytes = match header.width_type {
            0 => (header.size * header.width).div_ceil(8),
            1 => header.size * header.width,
            2 => header.size,
            _ => bail!("unsupported array encoding at {r}"),
        };
        ensure!(r + 8 + bytes <= self.data.len(), "node at {r} runs past the end of the file");
        Ok(header)
    }

    fn payload(&self, r: usize, h: &Header) -> &[u8] {
        let bytes = match h.width_type {
            0 => (h.size * h.width).div_ceil(8),
            1 => h.size * h.width,
            _ => h.size,
        };
        &self.data[r + 8..r + 8 + bytes]
    }

    /// Integer array values. Widths below 8 bits are unsigned; wider ones signed unless `unsigned`.
    fn ints_with(&self, r: usize, unsigned: bool) -> Result<Vec<i64>> {
        let h = self.header(r)?;
        ensure!(h.width_type == 0, "expected an integer array at {r}");
        let p = self.payload(r, &h);
        let w = h.width;
        Ok((0..h.size)
            .map(|i| match w {
                0 => 0,
                1 | 2 | 4 => ((p[i * w / 8] >> ((i * w) % 8)) & ((1u8 << w) - 1)) as i64,
                8 if unsigned => p[i] as i64,
                8 => p[i] as i8 as i64,
                16 if unsigned => u16::from_le_bytes([p[2 * i], p[2 * i + 1]]) as i64,
                16 => i16::from_le_bytes([p[2 * i], p[2 * i + 1]]) as i64,
                32 if unsigned => u32::from_le_bytes(p[4 * i..4 * i + 4].try_into().unwrap()) as i64,
                32 => i32::from_le_bytes(p[4 * i..4 * i + 4].try_into().unwrap()) as i64,
                _ => i64::from_le_bytes(p[8 * i..8 * i + 8].try_into().unwrap()),
            })
            .collect())
    }

    fn ints(&self, r: usize) -> Result<Vec<i64>> {
        self.ints_with(r, false)
    }

    /// A ref stored in an array with refs (`None` for null or a tagged integer).
    fn as_ref(v: i64) -> Option<usize> {
        (v != 0 && v & 1 == 0).then_some(v as usize)
    }

    fn tagged(v: i64) -> Result<i64> {
        ensure!(v & 1 == 1, "expected a tagged integer");
        Ok(v >> 1)
    }

    fn short_strings(&self, r: usize, h: &Header) -> Vec<Option<String>> {
        let p = self.payload(r, h);
        let w = h.width;
        (0..h.size)
            .map(|i| {
                if w == 0 {
                    return None;
                }
                let s = &p[i * w..(i + 1) * w];
                let pad = s[w - 1] as usize;
                (pad < w).then(|| String::from_utf8_lossy(&s[..w - 1 - pad]).into_owned())
            })
            .collect()
    }

    /// A string leaf of any of Realm's three encodings (short inline, medium, long).
    fn strings(&self, r: usize) -> Result<Vec<Option<String>>> {
        let h = self.header(r)?;
        if !h.has_refs {
            ensure!(h.width_type == 1, "unexpected short string leaf at {r}");
            return Ok(self.short_strings(r, &h));
        }
        let refs = self.ints(r)?;
        let trim = |b: &[u8]| String::from_utf8_lossy(b.strip_suffix(&[0]).unwrap_or(b)).into_owned();
        if h.context {
            // Long strings: one blob per value (null ref = null), each with a trailing zero.
            return refs
                .iter()
                .map(|&v| match Self::as_ref(v) {
                    None => Ok(None),
                    Some(b) => {
                        let bh = self.header(b)?;
                        Ok(Some(trim(self.payload(b, &bh))))
                    }
                })
                .collect();
        }
        // Medium strings: [end offsets, blob, nulls (optional)].
        ensure!(refs.len() >= 2, "bad medium string leaf at {r}");
        let offsets = self.ints(Self::as_ref(refs[0]).context("missing offsets")?)?;
        let blob_ref = Self::as_ref(refs[1]).context("missing blob")?;
        let bh = self.header(blob_ref)?;
        let blob = self.payload(blob_ref, &bh);
        let nulls = match refs.get(2).and_then(|&v| Self::as_ref(v)) {
            Some(n) => self.ints(n)?,
            None => Vec::new(),
        };
        let mut start = 0usize;
        offsets
            .iter()
            .enumerate()
            .map(|(i, &end)| {
                let end = end as usize;
                ensure!(start <= end && end <= blob.len(), "bad string offsets at {r}");
                let s = (nulls.get(i).copied().unwrap_or(0) == 0).then(|| trim(&blob[start..end]));
                start = end;
                Ok(s)
            })
            .collect()
    }

    pub fn table_names(&self) -> Result<Vec<String>> {
        let top = self.ints(self.top)?;
        let names_ref = Self::as_ref(*top.first().context("empty top array")?).context("no table names")?;
        let h = self.header(names_ref)?;
        Ok(self.short_strings(names_ref, &h).into_iter().map(Option::unwrap_or_default).collect())
    }

    pub fn table(&self, name: &str) -> Result<Table> {
        let names = self.table_names()?;
        let index = names.iter().position(|n| n == name).with_context(|| format!("no table {name}"))?;
        let top = self.ints(self.top)?;
        let tables = self.ints(Self::as_ref(top[1]).context("no tables")?)?;
        let t = self.ints(Self::as_ref(*tables.get(index).context("table list too short")?).context("null table")?)?;
        ensure!(t.len() >= 9, "table {name} is too short");
        let spec = self.ints(Self::as_ref(t[0]).context("no spec")?)?;
        ensure!(spec.len() >= 6, "spec of {name} is too short");
        let types = self.ints(Self::as_ref(spec[0]).context("no column types")?)?;
        let names_ref = Self::as_ref(spec[1]).context("no column names")?;
        let col_names = self.short_strings(names_ref, &self.header(names_ref)?);
        let keys = self.ints(Self::as_ref(spec[5]).context("no column keys")?)?;
        let opposite = |i: usize| -> Result<Vec<i64>> { Self::as_ref(t[i]).map(|r| self.ints(r)).unwrap_or(Ok(Vec::new())) };
        let (opp_tables, opp_cols) = (opposite(7)?, opposite(8)?);
        ensure!(keys.len() == types.len(), "column keys and types of {name} disagree");
        let columns = types
            .iter()
            .zip(&keys)
            .enumerate()
            .map(|(i, (&ty, &key))| {
                let target = |v: Option<&i64>| v.copied().filter(|&v| v != 0x7fff_ffff && v != i64::MAX);
                let leaf = (key & 0xffff) as usize;
                Column {
                    name: col_names.get(i).cloned().flatten().unwrap_or_default(),
                    ty: ty as u8,
                    leaf,
                    key,
                    // The opposite table/column arrays are indexed like cluster leaves, not spec positions.
                    target_table: target(opp_tables.get(leaf)),
                    target_column: target(opp_cols.get(leaf)),
                }
            })
            .collect();
        Ok(Table { name: name.to_string(), key: Self::tagged(t[3])?, columns, cluster: Self::as_ref(t[2]).context("no cluster tree")? })
    }

    /// Calls `f(row keys, column values)` for each cluster leaf of `table`, reading the given columns.
    pub fn scan(&self, table: &Table, columns: &[&Column], mut f: impl FnMut(&[i64], &[Values])) -> Result<()> {
        let mut stack = vec![(table.cluster, 0i64)];
        while let Some((node, base)) = stack.pop() {
            let h = self.header(node)?;
            let a = self.ints(node)?;
            if h.inner {
                ensure!(a.len() >= 3, "bad cluster node at {node}");
                let depth = Self::tagged(a[1])?;
                ensure!((1..8).contains(&depth), "bad cluster depth {depth}");
                let offsets = match Self::as_ref(a[0]) {
                    Some(r) => Some(self.ints_with(r, true)?),
                    None => None,
                };
                for (i, &child) in a[3..].iter().enumerate().rev() {
                    let offset = match &offsets {
                        Some(o) => *o.get(i).context("cluster key offsets too short")?,
                        None => (i as i64) << (depth * 8),
                    };
                    stack.push((Self::as_ref(child).context("null cluster child")?, base + offset));
                }
                continue;
            }
            ensure!(!a.is_empty(), "empty cluster leaf at {node}");
            let keys: Vec<i64> = match Self::as_ref(a[0]) {
                Some(r) => self.ints_with(r, true)?.into_iter().map(|k| base + k).collect(),
                None => (0..Self::tagged(a[0])?).map(|k| base + k).collect(),
            };
            let mut values = Vec::with_capacity(columns.len());
            for c in columns {
                let leaf = Self::as_ref(*a.get(1 + c.leaf).with_context(|| format!("cluster has no leaf for {}", c.name))?)
                    .with_context(|| format!("null leaf for {}", c.name))?;
                let v = match c.ty {
                    col_type::INT | col_type::BOOL => Values::Ints(self.ints(leaf)?),
                    col_type::LINK => Values::Links(self.ints(leaf)?.into_iter().map(|v| (v != 0).then(|| v - 1)).collect()),
                    col_type::STRING => Values::Strings(self.strings(leaf)?),
                    col_type::BACKLINK => Values::Backlinks(
                        self.ints(leaf)?
                            .into_iter()
                            .map(|v| match v {
                                0 => Ok(Vec::new()),
                                v if v & 1 == 1 => Ok(vec![v >> 1]),
                                r => {
                                    let h = self.header(r as usize)?;
                                    ensure!(!h.inner, "large backlink lists aren't supported");
                                    self.ints(r as usize)
                                }
                            })
                            .collect::<Result<_>>()?,
                    ),
                    t => bail!("column {} has unsupported type {t}", c.name),
                };
                let n = match &v {
                    Values::Ints(x) => x.len(),
                    Values::Links(x) => x.len(),
                    Values::Strings(x) => x.len(),
                    Values::Backlinks(x) => x.len(),
                };
                ensure!(n == keys.len(), "column {} has {n} values for {} rows", c.name, keys.len());
                values.push(v);
            }
            f(&keys, &values);
        }
        Ok(())
    }
}
