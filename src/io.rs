//! Copies et vérifications, avec progression et annulation.
use crate::job::{fail, Ctx, Event, Fail, Res, Step};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{atomic::{AtomicBool, Ordering}, mpsc::sync_channel},
    thread,
};

pub const CHUNK: usize = 4 << 20;

/// Tampon aligné sur 4 Kio : exigé par l'accès disque sans cache de Windows.
#[repr(align(4096))]
#[derive(Clone, Copy)]
#[allow(dead_code)]
struct Page([u8; 4096]);

pub struct Buf(Vec<Page>);
impl Buf {
    pub fn new(len: usize) -> Self { Buf(vec![Page([0; 4096]); len.div_ceil(4096)]) }
}
impl std::ops::Deref for Buf {
    type Target = [u8];
    // SAFETY : Page est un simple tableau d'octets, sans remplissage.
    fn deref(&self) -> &[u8] { unsafe { std::slice::from_raw_parts(self.0.as_ptr().cast(), self.0.len() * 4096) } }
}
impl std::ops::DerefMut for Buf {
    fn deref_mut(&mut self) -> &mut [u8] { unsafe { std::slice::from_raw_parts_mut(self.0.as_mut_ptr().cast(), self.0.len() * 4096) } }
}

#[derive(Clone, Copy)]
pub struct Ui<'a> { pub cancel: &'a AtomicBool, pub sink: &'a (dyn Fn(Event) + Sync) }
impl Ui<'_> {
    pub fn check(&self) -> Res<()> { if self.cancel.load(Ordering::Relaxed) { Err(Fail::Cancelled) } else { Ok(()) } }
    pub fn step(&self, s: Step) -> Res<()> { (self.sink)(Event::Step(s)); self.check() }
    pub fn at(&self, done: u64, total: u64) -> Res<()> { (self.sink)(Event::Progress(done, total)); self.check() }
}

fn read_full(r: &mut dyn Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        match r.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(n)
}

/// Lit `src` dans un fil séparé pendant que `each` traite les blocs (position, données complétées à `sector`).
fn stream(src: &mut (dyn Read + Send), len: u64, sector: usize, mut each: impl FnMut(u64, &[u8]) -> Res<()>) -> Res<()> {
    thread::scope(|s| {
        let (tx, rx) = sync_channel::<io::Result<(u64, usize, Buf)>>(3);
        s.spawn(move || {
            let mut pos = 0;
            while pos < len {
                let want = CHUNK.min((len - pos) as usize);
                let mut b = Buf::new(CHUNK);
                let r = read_full(src, &mut b[..want]).and_then(|n| if n == want { Ok((pos, want, b)) } else {
                    Err(io::Error::new(io::ErrorKind::UnexpectedEof, "l’image est incomplète"))
                });
                let stop = r.is_err();
                if tx.send(r).is_err() || stop { return }
                pos += want as u64;
            }
        });
        for m in rx {
            let (pos, n, b) = m.ctx("Lecture de l’image")?;
            each(pos, &b[..n.next_multiple_of(sector)])?;
        }
        Ok(())
    })
}

pub trait Disk: Read + Write + Seek {}
impl<T: Read + Write + Seek + ?Sized> Disk for T {}

/// Copie directe. Le premier bloc est écrit en dernier : une copie interrompue n'a pas l'air démarrable.
pub fn raw_copy(src: &mut (dyn Read + Send), len: u64, disk: &mut dyn Disk, sector: usize, ui: Ui) -> Res<()> {
    let mut first = None;
    let mut done = 0;
    stream(src, len, sector, |pos, b| {
        if pos == 0 {
            let mut f = Buf::new(b.len());
            f[..b.len()].copy_from_slice(b);
            first = Some((f, b.len()));
        } else {
            disk.seek(SeekFrom::Start(pos))?;
            disk.write_all(b).ctx("Écriture sur la clé")?;
        }
        done += b.len() as u64;
        ui.at(done.min(len), len)
    })?;
    if let Some((f, n)) = first {
        disk.seek(SeekFrom::Start(0))?;
        disk.write_all(&f[..n]).ctx("Écriture sur la clé")?;
    }
    disk.flush()?;
    Ok(())
}

pub fn raw_verify(src: &mut (dyn Read + Send), len: u64, disk: &mut dyn Disk, sector: usize, ui: Ui) -> Res<()> {
    disk.seek(SeekFrom::Start(0))?;
    let mut back = Buf::new(CHUNK);
    let mut done = 0;
    stream(src, len, sector, |_, b| {
        disk.read_exact(&mut back[..b.len()]).ctx("Relecture de la clé")?;
        if back[..b.len()] != *b { return fail("La clé ne relit pas ce qui a été écrit. Elle est probablement défectueuse."); }
        done += b.len() as u64;
        ui.at(done.min(len), len)
    })
}

/// Remplit tout le disque de zéros.
pub fn zero(disk: &mut dyn Disk, size: u64, ui: Ui) -> Res<()> { fill(disk, size, 0, 1, ui, |_, _| {}) }

fn fill(disk: &mut dyn Disk, size: u64, from: u64, passes: u64, ui: Ui, pat: impl Fn(u64, &mut [u8])) -> Res<()> {
    let mut b = Buf::new(CHUNK);
    let mut pos = 0;
    disk.seek(SeekFrom::Start(0))?;
    while pos < size {
        let n = CHUNK.min((size - pos) as usize);
        pat(pos, &mut b[..n]);
        disk.write_all(&b[..n]).ctx("Écriture sur la clé")?;
        pos += n as u64;
        ui.at(from + pos, size * passes)?;
    }
    disk.flush()?;
    Ok(())
}

/// Écrit un motif propre à chaque position puis relit : trouve aussi les fausses capacités.
pub fn bad_blocks(disk: &mut dyn Disk, size: u64, ui: Ui) -> Res<()> {
    let pat = |pos: u64, b: &mut [u8]| for (n, c) in b.chunks_exact_mut(8).enumerate() {
        c.copy_from_slice(&(pos + n as u64 * 8).wrapping_mul(0x9E37_79B9_7F4A_7C15).to_le_bytes());
    };
    fill(disk, size, 0, 2, ui, pat)?;
    let (mut b, mut want) = (Buf::new(CHUNK), Buf::new(CHUNK));
    let mut pos = 0;
    disk.seek(SeekFrom::Start(0))?;
    while pos < size {
        let n = CHUNK.min((size - pos) as usize);
        pat(pos, &mut want[..n]);
        disk.read_exact(&mut b[..n]).ctx("Relecture de la clé")?;
        if b[..n] != want[..n] {
            return fail(format!("Secteurs défectueux trouvés vers {:.1} Go. Cette clé n’est pas fiable, ou sa capacité est fausse.", pos as f64 / 1e9));
        }
        pos += n as u64;
        ui.at(size + pos, size * 2)?;
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry { pub rel: PathBuf, pub size: u64, pub dir: bool }

/// Arborescence complète, dossiers avant leur contenu.
pub fn tree(root: &Path) -> Res<Vec<Entry>> {
    let mut out = vec![];
    let mut todo = vec![PathBuf::new()];
    while let Some(d) = todo.pop() {
        for e in fs::read_dir(root.join(&d)).ctx("Lecture de l’image")? {
            let e = e?;
            let m = e.metadata()?;
            let rel = d.join(e.file_name());
            if m.is_dir() { todo.push(rel.clone()) }
            out.push(Entry { rel, size: if m.is_dir() { 0 } else { m.len() }, dir: m.is_dir() });
        }
    }
    out.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok(out)
}

/// Copie `list` ; `base`/`total` situent cette copie dans l'étape.
pub fn copy_files(src: &Path, dst: &Path, list: &[Entry], base: u64, total: u64, ui: Ui) -> Res<()> {
    let mut b = Buf::new(CHUNK);
    let mut done = base;
    for e in list {
        ui.check()?;
        let to = dst.join(&e.rel);
        let name = e.rel.display();
        if e.dir { fs::create_dir_all(&to).ctx(&format!("Création de {name}"))?; continue; }
        let mut r = File::open(src.join(&e.rel)).ctx(&format!("Lecture de {name}"))?;
        let mut w = File::create(&to).ctx(&format!("Écriture de {name}"))?;
        w.set_len(e.size).ctx(&format!("Écriture de {name}"))?;
        loop {
            let n = read_full(&mut r, &mut b).ctx(&format!("Lecture de {name}"))?;
            if n == 0 { break }
            w.write_all(&b[..n]).ctx(&format!("Écriture de {name}"))?;
            // Évite que Windows garde des gigaoctets en mémoire et fausse la progression.
            if e.size > 64 << 20 { w.sync_data().ctx(&format!("Écriture de {name}"))? }
            done += n as u64;
            ui.at(done, total)?;
        }
        w.sync_all().ctx(&format!("Écriture de {name}"))?;
    }
    Ok(())
}

pub fn verify_files(src: &Path, dst: &Path, list: &[Entry], base: u64, total: u64, ui: Ui) -> Res<()> {
    let (mut a, mut b) = (Buf::new(CHUNK), Buf::new(CHUNK));
    let mut done = base;
    for e in list.iter().filter(|e| !e.dir) {
        let name = e.rel.display();
        let mut r = File::open(src.join(&e.rel)).ctx(&format!("Lecture de {name}"))?;
        let mut w = File::open(dst.join(&e.rel)).ctx(&format!("Relecture de {name}"))?;
        loop {
            let n = read_full(&mut r, &mut a).ctx(&format!("Lecture de {name}"))?;
            let m = read_full(&mut w, &mut b).ctx(&format!("Relecture de {name}"))?;
            if a[..n] != b[..m] { return fail(format!("{name} est différent sur la clé. Elle est probablement défectueuse.")); }
            if n == 0 { break }
            done += n as u64;
            ui.at(done, total)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    static GO: AtomicBool = AtomicBool::new(false);
    const UI: Ui = Ui { cancel: &GO, sink: &|_| {} };

    fn data(n: usize) -> Vec<u8> { (0..n).map(|i| (i * 31 % 251) as u8).collect() }

    #[test]
    fn raw_roundtrip_pads_last_sector() {
        let src = data(CHUNK * 2 + 700);
        let mut disk = Cursor::new(vec![0xEE; CHUNK * 3]);
        raw_copy(&mut &src[..], src.len() as u64, &mut disk, 512, UI).unwrap();
        assert_eq!(disk.get_ref()[..src.len()], src[..]);
        assert_eq!(disk.get_ref()[src.len()..CHUNK * 2 + 1024], [0; 324]);
        raw_verify(&mut &src[..], src.len() as u64, &mut disk, 512, UI).unwrap();
        disk.get_mut()[CHUNK + 5] ^= 1;
        assert!(raw_verify(&mut &src[..], src.len() as u64, &mut disk, 512, UI).is_err());
    }

    #[test]
    fn cancelled_copy_never_writes_first_block() {
        let src = data(CHUNK * 4);
        let mut disk = Cursor::new(vec![0; CHUNK * 4]);
        let stop = AtomicBool::new(false);
        let sink = |e| if let Event::Progress(d, _) = e { if d > CHUNK as u64 { stop.store(true, Ordering::Relaxed) } };
        let r = raw_copy(&mut &src[..], src.len() as u64, &mut disk, 512, Ui { cancel: &stop, sink: &sink });
        assert_eq!(r, Err(Fail::Cancelled));
        assert_eq!(disk.get_ref()[..512], [0; 512]);
    }

    #[test]
    fn truncated_image_is_an_error() {
        let src = data(1000);
        assert!(raw_copy(&mut &src[..], 5000, &mut Cursor::new(vec![0; 8192]), 512, UI).is_err());
    }

    /// Clé contrefaite : les écritures au-delà de la vraie capacité retombent au début.
    struct Fake(Vec<u8>, u64);
    impl Read for Fake { fn read(&mut self, b: &mut [u8]) -> io::Result<usize> { let l = self.0.len() as u64; for x in b.iter_mut() { *x = self.0[(self.1 % l) as usize]; self.1 += 1 } Ok(b.len()) } }
    impl Write for Fake { fn write(&mut self, b: &[u8]) -> io::Result<usize> { let l = self.0.len() as u64; for x in b { self.0[(self.1 % l) as usize] = *x; self.1 += 1 } Ok(b.len()) } fn flush(&mut self) -> io::Result<()> { Ok(()) } }
    impl Seek for Fake { fn seek(&mut self, s: SeekFrom) -> io::Result<u64> { if let SeekFrom::Start(p) = s { self.1 = p } Ok(self.1) } }

    #[test]
    fn bad_blocks_catches_fake_capacity() {
        let n = CHUNK as u64;
        bad_blocks(&mut Fake(vec![0; CHUNK * 2], 0), n * 2, UI).unwrap();
        assert!(bad_blocks(&mut Fake(vec![0; CHUNK], 0), n * 2, UI).is_err());
    }
}
