//! Décompression DEFLATE (RFC 1951), sans dépendance.
//!
//! Sert à lire l'intérieur des fichiers Office (`.docx`, `.pptx`, `.xlsx`) et
//! OpenDocument, qui sont des archives ZIP. Implémentation directe de l'algorithme
//! canonique (codes de Huffman canoniques, blocs stockés, fixes et dynamiques), avec
//! une limite de taille de sortie pour ne jamais exploser la mémoire.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InflateError {
    /// Données tronquées.
    Eof,
    /// Flux invalide.
    Invalid(&'static str),
    /// La sortie dépasse la limite demandée.
    TooLarge,
}

struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
    buf: u64,
    cnt: u32,
}

impl<'a> Bits<'a> {
    fn need(&mut self, n: u32) -> Result<(), InflateError> {
        while self.cnt < n {
            let b = *self.data.get(self.pos).ok_or(InflateError::Eof)?;
            self.pos += 1;
            self.buf |= (b as u64) << self.cnt;
            self.cnt += 8;
        }
        Ok(())
    }

    fn bits(&mut self, n: u32) -> Result<u32, InflateError> {
        if n == 0 {
            return Ok(0);
        }
        self.need(n)?;
        let v = (self.buf & ((1u64 << n) - 1)) as u32;
        self.buf >>= n;
        self.cnt -= n;
        Ok(v)
    }

    fn align(&mut self) {
        let drop = self.cnt % 8;
        self.buf >>= drop;
        self.cnt -= drop;
    }
}

/// Code de Huffman canonique : nombre de codes par longueur et symboles triés.
struct Huffman {
    count: [u16; 16],
    symbol: Vec<u16>,
}

impl Huffman {
    fn new(lengths: &[u8]) -> Result<Huffman, InflateError> {
        let mut count = [0u16; 16];
        for &l in lengths {
            count[l as usize] += 1;
        }
        // Vérifie que le code n'est pas sur-souscrit (un code incomplet est toléré).
        let mut left: i32 = 1;
        for len in 1..16 {
            left <<= 1;
            left -= count[len] as i32;
            if left < 0 {
                return Err(InflateError::Invalid("code de Huffman sur-souscrit"));
            }
        }
        let mut offs = [0u16; 16];
        for len in 1..15 {
            offs[len + 1] = offs[len] + count[len];
        }
        let mut symbol = vec![0u16; lengths.len()];
        for (sym, &l) in lengths.iter().enumerate() {
            if l != 0 {
                symbol[offs[l as usize] as usize] = sym as u16;
                offs[l as usize] += 1;
            }
        }
        Ok(Huffman { count, symbol })
    }

    fn decode(&self, b: &mut Bits) -> Result<u16, InflateError> {
        let mut code: i32 = 0;
        let mut first: i32 = 0;
        let mut index: i32 = 0;
        for len in 1..16 {
            code |= b.bits(1)? as i32;
            let count = self.count[len] as i32;
            if code - count < first {
                return Ok(self.symbol[(index + (code - first)) as usize]);
            }
            index += count;
            first += count;
            first <<= 1;
            code <<= 1;
        }
        Err(InflateError::Invalid("code de Huffman inconnu"))
    }
}

const LEN_BASE: [u16; 29] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
const LEN_EXTRA: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13, 13];

fn codes(b: &mut Bits, out: &mut Vec<u8>, lit: &Huffman, dist: &Huffman, max: usize) -> Result<(), InflateError> {
    loop {
        let sym = lit.decode(b)?;
        if sym < 256 {
            if out.len() >= max {
                return Err(InflateError::TooLarge);
            }
            out.push(sym as u8);
        } else if sym == 256 {
            return Ok(());
        } else {
            let i = (sym - 257) as usize;
            if i >= 29 {
                return Err(InflateError::Invalid("longueur invalide"));
            }
            let len = LEN_BASE[i] as usize + b.bits(LEN_EXTRA[i] as u32)? as usize;
            let d = dist.decode(b)? as usize;
            if d >= 30 {
                return Err(InflateError::Invalid("distance invalide"));
            }
            let distance = DIST_BASE[d] as usize + b.bits(DIST_EXTRA[d] as u32)? as usize;
            if distance > out.len() {
                return Err(InflateError::Invalid("distance trop grande"));
            }
            let start = out.len() - distance;
            if out.len() + len > max {
                let room = max - out.len();
                for k in 0..room {
                    let byte = out[start + k];
                    out.push(byte);
                }
                return Err(InflateError::TooLarge);
            }
            for k in 0..len {
                let byte = out[start + k];
                out.push(byte);
            }
        }
    }
}

fn fixed_tables() -> (Huffman, Huffman) {
    let mut lengths = [0u8; 288];
    for (i, l) in lengths.iter_mut().enumerate() {
        *l = match i {
            0..=143 => 8,
            144..=255 => 9,
            256..=279 => 7,
            _ => 8,
        };
    }
    let lit = Huffman::new(&lengths).expect("table fixe valide");
    let dist = Huffman::new(&[5u8; 30]).expect("table fixe valide");
    (lit, dist)
}

fn dynamic_tables(b: &mut Bits) -> Result<(Huffman, Huffman), InflateError> {
    const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
    let nlen = b.bits(5)? as usize + 257;
    let ndist = b.bits(5)? as usize + 1;
    let ncode = b.bits(4)? as usize + 4;
    if nlen > 286 || ndist > 30 {
        return Err(InflateError::Invalid("trop de codes"));
    }
    let mut cl = [0u8; 19];
    for &o in ORDER.iter().take(ncode) {
        cl[o] = b.bits(3)? as u8;
    }
    let lencode = Huffman::new(&cl)?;
    let mut lengths = vec![0u8; nlen + ndist];
    let mut i = 0;
    while i < nlen + ndist {
        let sym = lencode.decode(b)?;
        match sym {
            0..=15 => {
                lengths[i] = sym as u8;
                i += 1;
            }
            16 => {
                if i == 0 {
                    return Err(InflateError::Invalid("répétition sans longueur précédente"));
                }
                let prev = lengths[i - 1];
                let rep = 3 + b.bits(2)? as usize;
                if i + rep > lengths.len() {
                    return Err(InflateError::Invalid("répétition trop longue"));
                }
                for _ in 0..rep {
                    lengths[i] = prev;
                    i += 1;
                }
            }
            17 | 18 => {
                let rep = if sym == 17 { 3 + b.bits(3)? as usize } else { 11 + b.bits(7)? as usize };
                if i + rep > lengths.len() {
                    return Err(InflateError::Invalid("répétition trop longue"));
                }
                i += rep; // déjà à zéro
            }
            _ => return Err(InflateError::Invalid("symbole de longueur invalide")),
        }
    }
    if lengths[256] == 0 {
        return Err(InflateError::Invalid("pas de code de fin de bloc"));
    }
    Ok((Huffman::new(&lengths[..nlen])?, Huffman::new(&lengths[nlen..])?))
}

/// Décompresse un flux DEFLATE brut (sans en-tête zlib), jusqu'à `max` octets.
pub fn inflate(data: &[u8], max: usize) -> Result<Vec<u8>, InflateError> {
    let mut out = Vec::with_capacity((data.len() * 3).min(max));
    inflate_into(data, max, &mut out)?;
    Ok(out)
}

/// Comme [`inflate`], mais renvoie le début du contenu quand il dépasse `max`
/// (suffisant pour en extraire des mots-clés).
pub fn inflate_prefix(data: &[u8], max: usize) -> Result<Vec<u8>, InflateError> {
    let mut out = Vec::with_capacity((data.len() * 3).min(max));
    match inflate_into(data, max, &mut out) {
        Ok(()) | Err(InflateError::TooLarge) => Ok(out),
        Err(e) => Err(e),
    }
}

fn inflate_into(data: &[u8], max: usize, out: &mut Vec<u8>) -> Result<(), InflateError> {
    let mut b = Bits { data, pos: 0, buf: 0, cnt: 0 };
    loop {
        let last = b.bits(1)?;
        match b.bits(2)? {
            0 => {
                b.align();
                b.buf = 0;
                b.cnt = 0;
                if b.pos + 4 > data.len() {
                    return Err(InflateError::Eof);
                }
                let len = u16::from_le_bytes([data[b.pos], data[b.pos + 1]]) as usize;
                let nlen = u16::from_le_bytes([data[b.pos + 2], data[b.pos + 3]]) as usize;
                if len != (!nlen & 0xffff) {
                    return Err(InflateError::Invalid("bloc stocké corrompu"));
                }
                b.pos += 4;
                if b.pos + len > data.len() {
                    return Err(InflateError::Eof);
                }
                if out.len() + len > max {
                    let room = max - out.len();
                    out.extend_from_slice(&data[b.pos..b.pos + room]);
                    return Err(InflateError::TooLarge);
                }
                out.extend_from_slice(&data[b.pos..b.pos + len]);
                b.pos += len;
            }
            1 => {
                let (lit, dist) = fixed_tables();
                codes(&mut b, out, &lit, &dist, max)?;
            }
            2 => {
                let (lit, dist) = dynamic_tables(&mut b)?;
                codes(&mut b, out, &lit, &dist, max)?;
            }
            _ => return Err(InflateError::Invalid("type de bloc invalide")),
        }
        if last == 1 {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
    }

    #[test]
    fn stored_block() {
        // bloc final stocké contenant "abc"
        let data = [0x01, 0x03, 0x00, 0xfc, 0xff, b'a', b'b', b'c'];
        assert_eq!(inflate(&data, 100).unwrap(), b"abc");
    }

    #[test]
    fn fixed_and_dynamic_blocks() {
        // Vecteurs produits par zlib (python : zlib.compressobj(9, DEFLATED, -15)).
        let fixed = unhex(include_str!("../testdata/fixed.hex").trim());
        let expected_fixed = "Facture EDF octobre 2026. ".repeat(3);
        assert_eq!(String::from_utf8(inflate(&fixed, 10_000).unwrap()).unwrap(), expected_fixed);

        let dynamic = unhex(include_str!("../testdata/dynamic.hex").trim());
        let out = inflate(&dynamic, 1_000_000).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with("Microéconomie : élasticité-prix de la demande"));
        assert_eq!(text.len(), include_str!("../testdata/dynamic.txt").len());
        assert_eq!(text, include_str!("../testdata/dynamic.txt"));
    }

    #[test]
    fn limits_and_errors() {
        let dynamic = unhex(include_str!("../testdata/dynamic.hex").trim());
        assert_eq!(inflate(&dynamic, 100), Err(InflateError::TooLarge));
        let prefix = inflate_prefix(&dynamic, 100).unwrap();
        assert_eq!(prefix.len(), 100);
        assert_eq!(&prefix[..], &include_str!("../testdata/dynamic.txt").as_bytes()[..100]);
        assert!(inflate(&dynamic[..dynamic.len() / 2], 1_000_000).is_err());
        assert!(inflate(&[0xff, 0xff, 0xff], 100).is_err());
    }
}
