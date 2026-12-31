//! Clés simulées par des fichiers temporaires : tests, et lancement de l'interface hors Windows.
use super::*;
use crate::{fat32, job::Ctx};
use std::{collections::HashMap, fs::{self, File}, io::{self, Read, Seek, SeekFrom, Write}, sync::{Arc, Mutex}};

#[derive(Default)]
pub struct State { pub opened: u32, pub parts: Vec<(PartSpec, String)> }

pub struct Demo {
    pub dir: PathBuf,
    pub drives: Mutex<Vec<Drive>>,
    /// ISO -> dossier qui joue le rôle de son contenu.
    pub isos: HashMap<PathBuf, PathBuf>,
    pub image_disk: Option<u32>,
    pub state: Arc<Mutex<State>>,
}

pub fn drive(number: u32, model: &str, size: u64, letter: char, used: u64) -> Drive {
    Drive { number, model: model.into(), serial: format!("SN{number}"), size, sector: 512, letters: vec![letter], used: Some(used) }
}

impl Demo {
    pub fn new(dir: PathBuf, drives: Vec<Drive>) -> Self {
        Demo { dir, drives: Mutex::new(drives), isos: HashMap::new(), image_disk: None, state: Default::default() }
    }
    pub fn sample() -> Self {
        let dir = std::env::temp_dir().join(format!("rufus-v2-demo-{}", std::process::id()));
        Self::new(dir, vec![drive(1, "SanDisk Ultra", 61_530_439_680, 'E', 41_200_000_000), drive(2, "Kingston DataTraveler", 30_943_995_904, 'F', 3_800_000_000)])
    }
    pub fn disk_file(&self, n: u32) -> PathBuf { self.dir.join(format!("disk{n}.img")) }
}

struct Dir(PathBuf);
impl Mounted for Dir { fn root(&self) -> &Path { &self.0 } }

struct Key { f: File, size: u64, dir: PathBuf, state: Arc<Mutex<State>>, parts: Vec<(PartSpec, u64, u64)> }
impl Read for Key { fn read(&mut self, b: &mut [u8]) -> io::Result<usize> { self.f.read(b) } }
impl Write for Key {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        // Mêmes contraintes que Windows : positions et tailles multiples du secteur.
        if b.len() % 512 != 0 || self.f.stream_position()? % 512 != 0 { return Err(io::Error::other("écriture non alignée")); }
        self.f.write(b)
    }
    fn flush(&mut self) -> io::Result<()> { self.f.flush() }
}
impl Seek for Key { fn seek(&mut self, p: SeekFrom) -> io::Result<u64> { self.f.seek(p) } }

impl Target for Key {
    fn partition(&mut self, _: Scheme, parts: &[PartSpec]) -> Res<()> {
        self.parts = layout(self.size, parts);
        self.state.lock().unwrap().parts = parts.iter().map(|p| (*p, String::new())).collect();
        Ok(())
    }
    fn format(&mut self, n: usize, cluster: Option<u32>, label: &str) -> Res<PathBuf> {
        let (spec, at, size) = self.parts[n];
        if spec.fs == Fs::Fat32 {
            let mut part = Slice { f: self.f.try_clone()?, at };
            fat32::format(&mut part, &fat32::Params { size, sector: 512, hidden: at, cluster, label, serial: 1 })?;
        }
        self.state.lock().unwrap().parts[n].1 = label.into();
        let d = self.dir.join(format!("part{n}"));
        fs::create_dir_all(&d)?;
        Ok(d)
    }
    fn flush_volumes(&mut self) -> Res<()> { Ok(()) }
}

struct Slice { f: File, at: u64 }
impl Write for Slice { fn write(&mut self, b: &[u8]) -> io::Result<usize> { self.f.write(b) } fn flush(&mut self) -> io::Result<()> { self.f.flush() } }
impl Seek for Slice { fn seek(&mut self, p: SeekFrom) -> io::Result<u64> { if let SeekFrom::Start(s) = p { self.f.seek(SeekFrom::Start(self.at + s)) } else { Err(io::ErrorKind::Unsupported.into()) } } }

impl Platform for Demo {
    fn drives(&self) -> Res<Vec<Drive>> { Ok(self.drives.lock().unwrap().clone()) }
    fn disk_of(&self, _: &Path) -> Option<u32> { self.image_disk }
    fn mount(&self, iso: &Path) -> Res<Box<dyn Mounted>> {
        Ok(Box::new(Dir(self.isos.get(iso).cloned().unwrap_or_else(|| iso.with_extension("d")))))
    }
    fn open(&self, d: &Drive) -> Res<Box<dyn Target>> {
        self.state.lock().unwrap().opened += 1;
        fs::create_dir_all(&self.dir)?;
        let f = File::options().read(true).write(true).create(true).truncate(true).open(self.disk_file(d.number)).ctx("Ouverture de la clé")?;
        f.set_len(d.size)?;
        Ok(Box::new(Key { f, size: d.size, dir: self.dir.clone(), state: self.state.clone(), parts: vec![] }))
    }
    fn split_wim(&self, _: &Path, swm: &Path, ui: Ui) -> Res<()> {
        fs::write(swm, b"swm1")?;
        fs::write(swm.with_file_name("install2.swm"), b"swm2")?;
        ui.at(100, 100)
    }
    fn locale(&self) -> Option<Locale> {
        Some(Locale { name: "fr-FR".into(), keyboard: "040c:0000040c".into(), timezone: "Romance Standard Time".into() })
    }
}
