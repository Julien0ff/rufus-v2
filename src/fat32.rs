//! Formatage FAT32. Windows refuse de créer du FAT32 au-delà de 32 Go, d'où cette version.
use crate::job::{fail, Res};
use std::io::{Seek, SeekFrom, Write};

const RESERVED: u32 = 32;
const MIB: usize = 1 << 20;

pub fn default_cluster(size: u64) -> u32 {
    match size >> 20 { 0..=260 => 512, 261..=8192 => 4096, 8193..=16384 => 8192, 16385..=32768 => 16384, _ => 32768 }
}

pub struct Params<'a> {
    pub size: u64,
    pub sector: u32,
    /// Position de la partition sur le disque, en octets.
    pub hidden: u64,
    pub cluster: Option<u32>,
    pub label: &'a str,
    pub serial: u32,
}

/// Écrit un système de fichiers vide. Toutes les écritures sont alignées sur 1 Mio.
pub fn format<W: Write + Seek + ?Sized>(w: &mut W, p: &Params) -> Res<()> {
    let bps = p.sector;
    let cluster = p.cluster.unwrap_or_else(|| default_cluster(p.size)).max(bps);
    let spc = cluster / bps;
    let total = p.size / bps as u64;
    if total > u32::MAX as u64 { return fail("FAT32 est limité à 2 To. Choisissez NTFS ou exFAT."); }
    let total = total as u32;
    let per = (bps / 4 * spc + 2) / 2;
    let fat = (total.saturating_sub(RESERVED)).div_ceil(per);
    let data = RESERVED + 2 * fat;
    let clusters = total.saturating_sub(data) / spc;
    if clusters < 65525 { return fail("La taille de cluster est trop grande pour cette clé en FAT32."); }
    if clusters > 0x0FFF_FFF5 { return fail("La taille de cluster est trop petite pour cette clé en FAT32."); }

    let mut label = [b' '; 11];
    for (d, s) in label.iter_mut().zip(p.label.to_ascii_uppercase().bytes()) { *d = s }
    let named = !p.label.is_empty();

    let mut b = vec![0u8; bps as usize];
    b[..11].copy_from_slice(b"\xEB\x58\x90MSWIN4.1");
    b[11..13].copy_from_slice(&(bps as u16).to_le_bytes());
    b[13] = spc as u8;
    b[14..16].copy_from_slice(&(RESERVED as u16).to_le_bytes());
    b[16] = 2;
    b[21] = 0xF8;
    b[24..26].copy_from_slice(&63u16.to_le_bytes());
    b[26..28].copy_from_slice(&255u16.to_le_bytes());
    b[28..32].copy_from_slice(&((p.hidden / bps as u64) as u32).to_le_bytes());
    b[32..36].copy_from_slice(&total.to_le_bytes());
    b[36..40].copy_from_slice(&fat.to_le_bytes());
    b[44..48].copy_from_slice(&2u32.to_le_bytes());
    b[48..50].copy_from_slice(&1u16.to_le_bytes());
    b[50..52].copy_from_slice(&6u16.to_le_bytes());
    b[64] = 0x80;
    b[66] = 0x29;
    b[67..71].copy_from_slice(&p.serial.to_le_bytes());
    b[71..82].copy_from_slice(if named { &label } else { b"NO NAME    " });
    b[82..90].copy_from_slice(b"FAT32   ");
    b[90..92].copy_from_slice(&[0xEB, 0xFE]); // pas de démarrage BIOS : boucle
    b[510..512].copy_from_slice(&[0x55, 0xAA]);

    let mut i = vec![0u8; bps as usize];
    i[..4].copy_from_slice(b"RRaA");
    i[484..488].copy_from_slice(b"rrAa");
    i[488..492].copy_from_slice(&(clusters - 1).to_le_bytes());
    i[492..496].copy_from_slice(&3u32.to_le_bytes());
    i[510..512].copy_from_slice(&[0x55, 0xAA]);

    // Zone système (réservé + 2 FAT + racine) remise à zéro, bloc par bloc ; l'en-tête en dernier.
    let end = (data + spc) as u64 * bps as u64;
    let put = |buf: &mut [u8], at: u64, src: &[u8], pos: u64| {
        for (k, v) in src.iter().enumerate() {
            let a = at + k as u64;
            if a >= pos && a < pos + buf.len() as u64 { buf[(a - pos) as usize] = *v }
        }
    };
    let s = bps as u64;
    let head: [u8; 12] = [0xF8, 0xFF, 0xFF, 0x0F, 0xFF, 0xFF, 0xFF, 0x0F, 0xFF, 0xFF, 0xFF, 0x0F];
    let mut vol = [0u8; 32];
    vol[..11].copy_from_slice(&label);
    vol[11] = 0x08;
    let mut chunks: Vec<u64> = (0..end.div_ceil(MIB as u64)).map(|n| n * MIB as u64).collect();
    chunks.rotate_left(1);
    for pos in chunks {
        let mut buf = vec![0u8; MIB.min((p.size - pos) as usize)];
        for base in [0, 6] {
            put(&mut buf, base * s, &b, pos);
            put(&mut buf, (base + 1) * s, &i, pos);
        }
        for n in 0..2 { put(&mut buf, (RESERVED + n * fat) as u64 * s, &head, pos) }
        if named { put(&mut buf, data as u64 * s, &vol, pos) }
        w.seek(SeekFrom::Start(pos))?;
        w.write_all(&buf)?;
    }
    w.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    fn make(gb: u64, cluster: Option<u32>, label: &str) -> std::fs::File {
        let mut f = tempfile::tempfile().unwrap();
        let size = gb << 30;
        f.set_len(size).unwrap();
        format(&mut f, &Params { size, sector: 512, hidden: MIB as u64, cluster, label, serial: 0x1234ABCD }).unwrap();
        f.seek(SeekFrom::Start(0)).unwrap();
        f
    }

    #[test]
    fn independent_reader_accepts_every_size() {
        for gb in [1, 7, 15, 31, 64, 128] {
            let f = make(gb, None, "win11");
            let fs = fatfs::FileSystem::new(f, fatfs::FsOptions::new()).unwrap();
            assert_eq!(fs.fat_type(), fatfs::FatType::Fat32);
            assert_eq!(fs.volume_label(), "WIN11");
            assert_eq!(fs.read_volume_label_from_root_dir().unwrap().unwrap(), "WIN11");
            let st = fs.stats().unwrap();
            assert_eq!(st.cluster_size(), default_cluster(gb << 30));
            assert_eq!(st.free_clusters(), st.total_clusters() - 1);
            let d = fs.root_dir().create_dir("sources").unwrap();
            d.create_file("un nom long.txt").unwrap().write_all(b"bonjour").unwrap();
            let mut s = String::new();
            fs.root_dir().open_file("sources/un nom long.txt").unwrap().read_to_string(&mut s).unwrap();
            assert_eq!(s, "bonjour");
        }
    }

    #[test]
    fn fat_covers_all_clusters() {
        for gb in [1u64, 31, 64, 200] {
            let mut f = make(gb, None, "");
            let mut b = [0u8; 512];
            f.seek(SeekFrom::Start(0)).unwrap();
            f.read_exact(&mut b).unwrap();
            let u = |a: usize| u32::from_le_bytes(b[a..a + 4].try_into().unwrap());
            let clusters = (u(32) - 32 - 2 * u(36)) / b[13] as u32;
            assert!(u(36) * 128 >= clusters + 2);
            let mut bak = [0u8; 512];
            f.seek(SeekFrom::Start(6 * 512)).unwrap();
            f.read_exact(&mut bak).unwrap();
            assert_eq!(b, bak);
        }
    }

    #[test]
    fn rejects_cluster_too_large() {
        let mut f = tempfile::tempfile().unwrap();
        let p = Params { size: 1 << 30, sector: 512, hidden: 0, cluster: Some(65536), label: "", serial: 0 };
        assert!(format(&mut f, &p).is_err());
    }
}
