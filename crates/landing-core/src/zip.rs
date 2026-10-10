//! Lecture minimale d'archives ZIP (sans dépendance) : liste des entrées et
//! lecture d'une entrée stockée ou compressée (deflate). Suffisant pour les
//! formats Office et OpenDocument ; pas de ZIP64 ni de chiffrement.

use crate::inflate::inflate_prefix;

#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    method: u16,
    compressed_size: usize,
    uncompressed_size: usize,
    local_offset: usize,
}

pub struct Zip<'a> {
    data: &'a [u8],
    pub entries: Vec<Entry>,
}

fn u16_at(d: &[u8], o: usize) -> Option<u16> {
    d.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]))
}

fn u32_at(d: &[u8], o: usize) -> Option<u32> {
    d.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

impl<'a> Zip<'a> {
    /// Lit le répertoire central. `None` si ce n'est pas une archive ZIP lisible.
    pub fn open(data: &'a [u8]) -> Option<Zip<'a>> {
        if data.len() < 22 {
            return None;
        }
        // Fin du répertoire central : cherchée à rebours (commentaire de 64 Ko max).
        let min = data.len().saturating_sub(22 + 65_535);
        let eocd = (min..=data.len() - 22).rev().find(|&i| u32_at(data, i) == Some(0x0605_4b50))?;
        let total = u16_at(data, eocd + 10)? as usize;
        let cd_offset = u32_at(data, eocd + 16)? as usize;
        let mut entries = Vec::with_capacity(total);
        let mut p = cd_offset;
        for _ in 0..total {
            if u32_at(data, p)? != 0x0201_4b50 {
                return None;
            }
            let method = u16_at(data, p + 10)?;
            let compressed_size = u32_at(data, p + 20)? as usize;
            let uncompressed_size = u32_at(data, p + 24)? as usize;
            let name_len = u16_at(data, p + 28)? as usize;
            let extra_len = u16_at(data, p + 30)? as usize;
            let comment_len = u16_at(data, p + 32)? as usize;
            let local_offset = u32_at(data, p + 42)? as usize;
            let name = String::from_utf8_lossy(data.get(p + 46..p + 46 + name_len)?).into_owned();
            entries.push(Entry { name, method, compressed_size, uncompressed_size, local_offset });
            p += 46 + name_len + extra_len + comment_len;
        }
        Some(Zip { data, entries })
    }

    /// Contenu décompressé d'une entrée (au plus `max` octets).
    pub fn read(&self, name: &str, max: usize) -> Option<Vec<u8>> {
        let e = self.entries.iter().find(|e| e.name == name)?;
        self.read_entry(e, max)
    }

    pub fn read_entry(&self, e: &Entry, max: usize) -> Option<Vec<u8>> {
        let d = self.data;
        let o = e.local_offset;
        if u32_at(d, o)? != 0x0403_4b50 {
            return None;
        }
        let start = o + 30 + u16_at(d, o + 26)? as usize + u16_at(d, o + 28)? as usize;
        let raw = d.get(start..start + e.compressed_size)?;
        match e.method {
            0 => Some(raw[..raw.len().min(max)].to_vec()),
            // Au-delà de la limite, on garde le début : suffisant pour des mots-clés.
            8 => inflate_prefix(raw, max.min(e.uncompressed_size.max(1))).ok(),
            _ => None,
        }
    }
}
