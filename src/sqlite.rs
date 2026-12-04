//! Read-only SQLite reader, enough to read another program's database.
//!
//! Impure by design: no crate, no `sqlite3` binary, no writes. It understands
//! the file format only (B-tree pages, record decoding, overflow chains), which
//! is all a launcher needs to pull a game list out of Lutris' `pga.db`.

/// One value inside a record.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Int(i64),
    Real(f64),
    Text(String),
    Blob(Vec<u8>),
}

impl Value {
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Value::Int(v) => Some(*v),
            Value::Real(v) => Some(*v as i64),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Text(s) => Some(s),
            _ => None,
        }
    }
}

/// An open database held in memory (these files are small - kilobytes).
pub struct Db {
    data: Vec<u8>,
    page_size: usize,
    usable: usize,
}

/// A table plus the column names from its CREATE statement.
pub struct Table {
    columns: Vec<String>,
    rows: Vec<Vec<Value>>,
    rowids: Vec<i64>,
}

impl Table {
    #[allow(dead_code)]
    pub fn columns(&self) -> &[String] {
        &self.columns
    }

    pub fn rows(&self) -> &[Vec<Value>] {
        &self.rows
    }

    /// The rowid of a row. An `INTEGER PRIMARY KEY` column is stored as NULL in
    /// the record - its value is the rowid - so callers that want such an id
    /// must come here.
    pub fn rowid(&self, index: usize) -> Option<i64> {
        self.rowids.get(index).copied()
    }

    /// All rows as name -> value pairs, so callers can pick columns by name
    /// without depending on column order.
    #[allow(dead_code)]
    pub fn named_rows(&self) -> Vec<Vec<(&str, &Value)>> {
        self.rows
            .iter()
            .map(|row| {
                self.columns
                    .iter()
                    .map(|c| c.as_str())
                    .zip(row.iter())
                    .collect()
            })
            .collect()
    }

    /// Column index for a name, case-insensitively.
    pub fn column(&self, name: &str) -> Option<usize> {
        self.columns
            .iter()
            .position(|c| c.eq_ignore_ascii_case(name))
    }
}

fn u16_at(data: &[u8], at: usize) -> Result<usize, String> {
    data.get(at..at + 2)
        .map(|b| u16::from_be_bytes([b[0], b[1]]) as usize)
        .ok_or_else(|| "database is truncated".to_string())
}

fn u32_at(data: &[u8], at: usize) -> Result<u32, String> {
    data.get(at..at + 4)
        .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or_else(|| "database is truncated".to_string())
}

impl Db {
    pub fn open(path: &std::path::Path) -> Result<Db, String> {
        let data = std::fs::read(path).map_err(|e| format!("Could not read {}: {e}", path.display()))?;
        Db::parse(data)
    }

    pub fn parse(data: Vec<u8>) -> Result<Db, String> {
        if data.len() < 100 || &data[..16] != b"SQLite format 3\0" {
            return Err("not a SQLite database".to_string());
        }
        let mut page_size = u16_at(&data, 16)?;
        if page_size == 1 {
            page_size = 65536;
        }
        if page_size < 512 || !page_size.is_power_of_two() || data.len() < page_size {
            return Err("database page size is not valid".to_string());
        }
        let reserved = data.get(20).copied().unwrap_or(0) as usize;
        let usable = page_size.saturating_sub(reserved);
        Ok(Db {
            data,
            page_size,
            usable,
        })
    }

    fn page(&self, number: u32) -> Result<&[u8], String> {
        if number == 0 {
            return Err("page number 0 is not valid".to_string());
        }
        let start = (number as usize - 1) * self.page_size;
        self.data
            .get(start..start + self.page_size)
            .ok_or_else(|| format!("page {number} is past the end of the file"))
    }

    /// Read every row of `name`.
    pub fn table(&self, name: &str) -> Result<Table, String> {
        let master = self.read_rows(1, None)?;
        let mut root = None;
        let mut sql = String::new();
        for (_, row) in &master {
            let kind = row.first().and_then(|v| v.as_str()).unwrap_or("");
            let table_name = row.get(1).and_then(|v| v.as_str()).unwrap_or("");
            if kind == "table" && table_name.eq_ignore_ascii_case(name) {
                root = row.get(3).and_then(|v| v.as_i64()).map(|v| v as u32);
                sql = row.get(4).and_then(|v| v.as_str()).unwrap_or("").to_string();
                break;
            }
        }
        let root = root.ok_or_else(|| format!("no table named {name}"))?;
        let mut rows = Vec::new();
        let mut rowids = Vec::new();
        for (rowid, values) in self.read_rows(root, None)? {
            rowids.push(rowid);
            rows.push(values);
        }
        Ok(Table {
            columns: column_names(&sql),
            rows,
            rowids,
        })
    }

    /// Walk a table b-tree, collecting records.
    fn read_rows(&self, root: u32, limit: Option<usize>) -> Result<Vec<(i64, Vec<Value>)>, String> {
        let mut out = Vec::new();
        let mut stack = vec![root];
        let mut guard = 0usize;
        while let Some(page_no) = stack.pop() {
            guard += 1;
            if guard > 10_000 {
                return Err("database b-tree is too deep or loops".to_string());
            }
            let page = self.page(page_no)?;
            // Page 1 carries the 100-byte file header before its b-tree header.
            let base = if page_no == 1 { 100 } else { 0 };
            let kind = *page.get(base).ok_or("empty page")?;
            let cell_count = u16_at(page, base + 3)?;
            match kind {
                0x05 => {
                    // Interior table page: children then the right-most one.
                    for i in 0..cell_count {
                        let cell = u16_at(page, base + 12 + i * 2)?;
                        stack.push(u32_at(page, cell)?);
                    }
                    stack.push(u32_at(page, base + 8)?);
                }
                0x0d => {
                    for i in 0..cell_count {
                        let cell = u16_at(page, base + 8 + i * 2)?;
                        out.push(self.read_cell(page, cell)?);
                        if let Some(max) = limit {
                            if out.len() >= max {
                                return Ok(out);
                            }
                        }
                    }
                }
                other => return Err(format!("unsupported b-tree page type {other:#04x}")),
            }
        }
        Ok(out)
    }

    /// Decode one leaf cell (payload length, rowid, then the record payload,
    /// with an overflow chain when the record spills onto further pages).
    fn read_cell(&self, page: &[u8], cell: usize) -> Result<(i64, Vec<Value>), String> {
        let (payload_len, after_len) = varint(page, cell)?;
        let (rowid, after_rowid) = varint(page, after_len)?;
        // SQLite's rule for how much of a record stays on the leaf page
        // (btree.c, fillInCell): the remainder is padded so that the overflow
        // payload pages are not left with a runt.
        let max_local = self.usable.saturating_sub(35);
        let min_local = (self.usable.saturating_sub(12)) * 32 / 255 - 23;
        let local = if payload_len <= max_local {
            payload_len
        } else {
            let surplus = min_local + (payload_len - min_local) % (self.usable.saturating_sub(4));
            if surplus <= max_local {
                surplus
            } else {
                min_local
            }
        };
        let start = after_rowid;
        let mut payload = page
            .get(start..start + local)
            .ok_or("record is truncated")?
            .to_vec();
        if local < payload_len {
            // Follow the overflow page chain: 4-byte next page, then page data.
            let mut next = u32_at(page, start + local)?;
            let mut left = payload_len - local;
            let mut hops = 0usize;
            while next != 0 && left > 0 {
                hops += 1;
                if hops > 10_000 {
                    return Err("overflow chain loops".to_string());
                }
                let page = self.page(next)?;
                next = u32_at(page, 0)?;
                let take = left.min(self.usable.saturating_sub(4));
                payload.extend_from_slice(
                    page.get(4..4 + take).ok_or("overflow page is truncated")?,
                );
                left -= take;
            }
            if left > 0 {
                return Err("record payload is incomplete".to_string());
            }
        }
        Ok((rowid as i64, record(&payload)?))
    }
}

/// Decode a record: header of serial types, then the values in order.
fn record(payload: &[u8]) -> Result<Vec<Value>, String> {
    let (header_len, mut at) = varint(payload, 0)?;
    if header_len > payload.len() {
        return Err("record header is truncated".to_string());
    }
    let mut types = Vec::new();
    while at < header_len {
        let (t, next) = varint(payload, at)?;
        types.push(t);
        at = next;
    }
    let mut body = header_len;
    let mut out = Vec::with_capacity(types.len());
    for t in types {
        let (value, used) = match t {
            0 => (Value::Null, 0),
            1..=6 => {
                let n = t as usize;
                let bytes = payload.get(body..body + n).ok_or("record body is truncated")?;
                let mut v: i64 = 0;
                for b in bytes {
                    v = (v << 8) | *b as i64;
                }
                // Sign-extend for the narrower widths.
                let bits = (8 - n) * 8;
                (Value::Int((v << bits) >> bits), n)
            }
            7 => {
                let bytes = payload.get(body..body + 8).ok_or("record body is truncated")?;
                let mut buf = [0u8; 8];
                buf.copy_from_slice(bytes);
                (Value::Real(f64::from_bits(u64::from_be_bytes(buf))), 8)
            }
            8 => (Value::Int(0), 0),
            9 => (Value::Int(1), 0),
            10 | 11 => (Value::Null, 0),
            n if n >= 12 => {
                let (len, is_text) = if n % 2 == 0 {
                    ((n - 12) / 2, false)
                } else {
                    ((n - 13) / 2, true)
                };
                let len = len as usize;
                let bytes = payload.get(body..body + len).ok_or("record body is truncated")?;
                let value = if is_text {
                    Value::Text(String::from_utf8_lossy(bytes).into_owned())
                } else {
                    Value::Blob(bytes.to_vec())
                };
                (value, len)
            }
            _ => (Value::Null, 0),
        };
        body += used;
        out.push(value);
    }
    Ok(out)
}

/// SQLite's variable-length integer: 1-9 bytes, 7 bits each, high bit means
/// "another byte follows"; the ninth byte contributes all 8 bits.
fn varint(data: &[u8], at: usize) -> Result<(usize, usize), String> {
    let mut value: u64 = 0;
    for i in 0..9 {
        let byte = *data
            .get(at + i)
            .ok_or_else(|| "varint is truncated".to_string())?;
        if i == 8 {
            value = (value << 8) | byte as u64;
            return Ok((value as usize, at + 9));
        }
        value = (value << 7) | (byte & 0x7f) as u64;
        if byte & 0x80 == 0 {
            return Ok((value as usize, at + i + 1));
        }
    }
    Err("varint is too long".to_string())
}

/// Column names out of `CREATE TABLE x (a INTEGER, b TEXT, ...)`.
fn column_names(sql: &str) -> Vec<String> {
    let Some(open) = sql.find('(') else {
        return Vec::new();
    };
    let mut names = Vec::new();
    for part in split_top_level(&sql[open + 1..]) {
        let name = unquote(part.trim());
        let lower = name.to_ascii_lowercase();
        // Table constraints start with a keyword, not a column name.
        if name.is_empty()
            || ["primary", "unique", "check", "foreign", "constraint"]
                .iter()
                .any(|kw| lower.starts_with(kw))
        {
            continue;
        }
        names.push(name);
    }
    names
}

/// Split on commas that are not inside parentheses or quotes.
fn split_top_level(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    for (i, c) in text.char_indices() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                }
            }
            None => match c {
                '\'' | '"' | '`' => quote = Some(c),
                '(' => depth += 1,
                ')' => {
                    if depth == 0 {
                        // End of the column list.
                        parts.push(&text[start..i]);
                        return parts;
                    }
                    depth -= 1;
                }
                ',' if depth == 0 => {
                    parts.push(&text[start..i]);
                    start = i + 1;
                }
                _ => {}
            },
        }
    }
    parts.push(&text[start..]);
    parts
}

fn unquote(text: &str) -> String {
    let t = text.trim();
    for q in ['"', '`', '[', '\''] {
        if let Some(rest) = t.strip_prefix(q) {
            let close = if q == '[' { ']' } else { q };
            if let Some(end) = rest.find(close) {
                return rest[..end].to_string();
            }
        }
    }
    // Otherwise the name ends at the first space.
    t.split_whitespace().next().unwrap_or("").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The fixture is a real SQLite file (written once with Python's sqlite3)
    /// holding the columns Lutris uses, so the reader is tested against bytes
    /// produced by SQLite itself rather than by hand.
    fn fixture() -> Db {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/testdata/lutris.db");
        Db::open(&path).expect("fixture database should open")
    }

    #[test]
    fn reads_text_and_integer_columns() {
        let db = fixture();
        let games = db.table("games").expect("games table");
        let names = games.columns();
        assert!(names.contains(&"name".to_string()), "columns: {names:?}");
        assert!(names.contains(&"playtime".to_string()), "columns: {names:?}");
        assert_eq!(games.rows().len(), 4);
        let first = &games.rows()[0];
        // `id INTEGER PRIMARY KEY` is an alias for the rowid, so SQLite stores
        // NULL there and Table::rowid carries the real value.
        assert_eq!(first[0], Value::Null);
        assert_eq!(games.rowid(0), Some(1));
        assert_eq!(first[1].as_str(), Some("Black mesa"));
        assert_eq!(first[2].as_str(), Some("black-mesa"));
        assert_eq!(first[3].as_str(), Some("wine"));
        assert_eq!(first[4].as_str(), Some(""));
        assert_eq!(first[5].as_str(), Some(""));
        assert_eq!(first[6], Value::Int(1));
        assert_eq!(first[7], Value::Null);
        assert_eq!(first[8].as_str(), Some("black-mesa-1"));
        assert_eq!(first[9], Value::Real(12.5));
    }

    #[test]
    fn finds_columns_by_name_whatever_the_order() {
        let db = fixture();
        let games = db.table("games").expect("games table");
        let name = games.column("NAME").expect("name column");
        let runner = games.column("runner").expect("runner column");
        assert_eq!(games.rows()[1][name].as_str(), Some("Native game"));
        assert_eq!(games.rows()[1][runner].as_str(), Some("linux"));
    }

    #[test]
    fn survives_a_row_larger_than_one_page() {
        // The fixture's second statement stores a ~5 KB description, which
        // SQLite spills onto overflow pages; the reader has to stitch it back.
        let db = fixture();
        let notes = db.table("notes").expect("notes table");
        let body = notes.rows()[0][1].as_str().expect("text body");
        assert_eq!(body.len(), 5000);
        assert!(body.starts_with("overflow-"));
        assert!(body.ends_with("-end"));
    }

    #[test]
    fn rejects_files_that_are_not_databases() {
        assert!(Db::parse(b"not a database at all".to_vec()).is_err());
    }

    #[test]
    fn splits_column_definitions_without_tripping_over_nested_commas() {
        let sql = "CREATE TABLE games (id INTEGER PRIMARY KEY, name VARCHAR(255) NOT NULL, \
                   amount DECIMAL(10,2), \"weird name\" TEXT, note TEXT DEFAULT 'a,b')";
        assert_eq!(
            column_names(sql),
            vec!["id", "name", "amount", "weird name", "note"]
        );
    }
}
