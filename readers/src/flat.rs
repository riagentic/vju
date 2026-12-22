//! FlatBuffers, read without a schema: a table's fields by their slot,
//! every offset checked against the buffer. Arrow's messages, Feather's
//! footer and a TensorFlow Lite model are FlatBuffers.

/// A table at a place in a buffer.
#[derive(Clone, Copy)]
pub struct Table<'a> {
    b: &'a [u8],
    at: usize,
}

/// A vector: where its first element is, and how many there are.
#[derive(Clone, Copy)]
pub struct Vector<'a> {
    b: &'a [u8],
    at: usize,
    len: usize,
}

fn le32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn le16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?))
}

/// The place an offset stored at `at` points to.
fn follow(b: &[u8], at: usize) -> Option<usize> {
    let to = at.checked_add(le32(b, at)? as usize)?;
    (to < b.len()).then_some(to)
}

macro_rules! scalars {
    ($($name:ident: $t:ty;)*) => {$(
        /// The scalar in slot `i`, when the table has it.
        pub fn $name(&self, i: usize) -> Option<$t> {
            let at = self.slot(i)?;
            let n = std::mem::size_of::<$t>();
            Some(<$t>::from_le_bytes(self.b.get(at..at.checked_add(n)?)?.try_into().ok()?))
        }
    )*};
}

impl<'a> Table<'a> {
    /// The buffer's root table.
    pub fn root(b: &'a [u8]) -> Option<Self> {
        Self::at(b, follow(b, 0)?)
    }

    fn at(b: &'a [u8], at: usize) -> Option<Self> {
        let t = Self { b, at };
        t.vtable().map(|_| t)
    }

    /// Where the table's vtable is, and its size.
    fn vtable(&self) -> Option<(usize, usize)> {
        let back = le32(self.b, self.at)? as i32;
        let vt = usize::try_from(self.at as i64 - i64::from(back)).ok()?;
        let size = le16(self.b, vt)? as usize;
        (size >= 4 && vt.checked_add(size)? <= self.b.len()).then_some((vt, size))
    }

    /// Where slot `i`'s value is, when the table has it.
    fn slot(&self, i: usize) -> Option<usize> {
        let (vt, size) = self.vtable()?;
        let entry = 4 + 2 * i;
        if entry + 2 > size {
            return None;
        }
        match le16(self.b, vt + entry)? {
            0 => None,
            off => self.at.checked_add(off as usize),
        }
    }

    scalars! {
        u8: u8; i8: i8; i16: i16; u16: u16; i32: i32; u32: u32; i64: i64; u64: u64; f32: f32;
    }

    pub fn bool(&self, i: usize) -> Option<bool> {
        self.u8(i).map(|v| v != 0)
    }

    /// The table slot `i` points to.
    pub fn table(&self, i: usize) -> Option<Table<'a>> {
        Table::at(self.b, follow(self.b, self.slot(i)?)?)
    }

    /// The vector slot `i` points to.
    pub fn vec(&self, i: usize) -> Option<Vector<'a>> {
        let at = follow(self.b, self.slot(i)?)?;
        Some(Vector { b: self.b, at: at.checked_add(4)?, len: le32(self.b, at)? as usize })
    }

    /// The text slot `i` points to.
    pub fn str(&self, i: usize) -> Option<String> {
        self.vec(i).and_then(|v| v.bytes(1)).map(|b| String::from_utf8_lossy(b).into_owned())
    }
}

impl<'a> Vector<'a> {
    /// How many elements the vector says it has.
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The elements' bytes, each `size` wide: scalars or structs.
    pub fn bytes(&self, size: usize) -> Option<&'a [u8]> {
        self.b.get(self.at..self.at.checked_add(self.len.checked_mul(size)?)?)
    }

    /// Element `k` of a vector of structs or scalars `size` wide.
    pub fn item(&self, k: usize, size: usize) -> Option<&'a [u8]> {
        if k >= self.len {
            return None;
        }
        let at = self.at.checked_add(k.checked_mul(size)?)?;
        self.b.get(at..at.checked_add(size)?)
    }

    /// Element `k` of a vector of tables.
    pub fn table(&self, k: usize) -> Option<Table<'a>> {
        if k >= self.len {
            return None;
        }
        Table::at(self.b, follow(self.b, self.at.checked_add(k.checked_mul(4)?)?)?)
    }

    /// Element `k` of a vector of texts.
    pub fn str(&self, k: usize) -> Option<String> {
        if k >= self.len {
            return None;
        }
        let at = follow(self.b, self.at.checked_add(k.checked_mul(4)?)?)?;
        let n = le32(self.b, at)? as usize;
        self.b.get(at + 4..(at + 4).checked_add(n)?).map(|b| String::from_utf8_lossy(b).into_owned())
    }

    /// The tables of a vector of tables, as far as they read.
    pub fn tables(&self) -> impl Iterator<Item = Table<'a>> + '_ {
        (0..self.len.min(self.b.len() / 4)).map_while(|k| self.table(k))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_table_reads_its_slots_and_refuses_what_lies_outside() {
        // root offset 12; vtable at 4 (size 8, table 8, slots at 4 and 0);
        // the table at 12 holds one u32.
        let b = [12, 0, 0, 0, 8, 0, 8, 0, 4, 0, 0, 0, 8, 0, 0, 0, 42, 0, 0, 0];
        let t = Table::root(&b).unwrap();
        assert_eq!(t.u32(0), Some(42));
        assert_eq!(t.u32(1), None);
        assert_eq!(t.u32(9), None);
        assert!(t.vec(0).and_then(|v| v.bytes(1)).is_none());
        for end in 0..b.len() {
            let _ = Table::root(&b[..end]).and_then(|t| t.u32(0));
        }
        assert!(Table::root(&[200, 0, 0, 0]).is_none());
    }
}
