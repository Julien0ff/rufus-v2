//! Ce que l'utilisateur demande, et ce que l'appli lui répond.
use crate::{image::ImageInfo, unattend::Unattend};
use std::{fmt, path::PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scheme { Gpt, Mbr }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fs { Fat32, Ntfs, ExFat }

impl Fs {
    pub fn name(self) -> &'static str {
        match self { Fs::Fat32 => "FAT32", Fs::Ntfs => "NTFS", Fs::ExFat => "exFAT" }
    }
    pub fn max_label(self) -> usize {
        match self { Fs::Ntfs => 32, _ => 11 }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Drive {
    pub number: u32,
    pub model: String,
    pub serial: String,
    pub size: u64,
    pub sector: u32,
    pub letters: Vec<char>,
    pub used: Option<u64>,
}

impl Drive {
    /// Même clé physique ? (le numéro de disque peut être réattribué par Windows)
    pub fn same_device(&self, o: &Drive) -> bool {
        (self.number, &self.model, &self.serial, self.size) == (o.number, &o.model, &o.serial, o.size)
    }
}

#[derive(Clone, Debug)]
pub struct Image { pub path: PathBuf, pub info: ImageInfo }

#[derive(Clone, Debug)]
pub struct Job {
    pub drive: Drive,
    pub image: Option<Image>,
    pub scheme: Scheme,
    pub fs: Fs,
    /// Octets ; `None` = automatique.
    pub cluster: Option<u32>,
    pub label: String,
    pub quick: bool,
    pub verify: bool,
    pub bad_blocks: bool,
    pub unattend: Unattend,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step { BadBlocks, Erase, Format, Copy, Split, Verify, Finish }

impl Step {
    pub fn text(self) -> &'static str {
        match self {
            Step::BadBlocks => "Recherche de défauts",
            Step::Erase => "Effacement complet",
            Step::Format => "Formatage",
            Step::Copy => "Copie",
            Step::Split => "Copie de Windows",
            Step::Verify => "Vérification",
            Step::Finish => "Finalisation",
        }
    }
}

/// Avancement global de 0 à 1 : ne recule jamais d'une étape à l'autre.
pub struct Overall(Vec<(Step, f32)>);

impl Overall {
    pub fn new(j: &Job) -> Self {
        let win = matches!(&j.image, Some(i) if i.info.kind != crate::image::Kind::Raw);
        let raw = j.image.is_some() && !win;
        let split = win && j.fs == Fs::Fat32 && j.image.as_ref().is_some_and(|i| i.info.size > u32::MAX as u64);
        // Poids = durée relative approximative.
        Overall([(Step::BadBlocks, 20.0, j.bad_blocks), (Step::Erase, 10.0, !j.quick && !raw), (Step::Format, 0.4, !raw),
            (Step::Copy, 5.0, j.image.is_some()), (Step::Split, 8.0, split), (Step::Verify, 3.0, j.verify && j.image.is_some()), (Step::Finish, 0.2, true)]
            .into_iter().filter(|s| s.2).map(|s| (s.0, s.1)).collect())
    }
    pub fn at(&self, step: Step, part: f32) -> f32 {
        let total: f32 = self.0.iter().map(|s| s.1).sum();
        let mut before = 0.0;
        for (s, w) in &self.0 {
            if *s == step { return (before + w * part.clamp(0.0, 1.0)) / total; }
            before += w;
        }
        0.0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    Step(Step),
    /// Octets faits / total de l'étape en cours.
    Progress(u64, u64),
}

#[derive(Debug, PartialEq)]
pub enum Fail { Cancelled, Msg(String) }

pub type Res<T> = Result<T, Fail>;

pub fn fail<T>(m: impl Into<String>) -> Res<T> { Err(Fail::Msg(m.into())) }

impl fmt::Display for Fail {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self { Fail::Cancelled => f.write_str("Annulé"), Fail::Msg(m) => f.write_str(m) }
    }
}

impl From<std::io::Error> for Fail {
    fn from(e: std::io::Error) -> Self {
        // Codes Windows d'un périphérique qui n'est plus là.
        if cfg!(windows) && matches!(e.raw_os_error(), Some(21 | 31 | 55 | 433 | 1006 | 1110 | 1112 | 1167)) {
            return Fail::Msg("La clé ne répond plus. Rebranchez-la directement sur le PC, puis recommencez.".into());
        }
        Fail::Msg(e.to_string())
    }
}

/// Ajoute le contexte (« Ouverture de la clé : accès refusé »).
pub trait Ctx<T> { fn ctx(self, what: &str) -> Res<T>; }
impl<T, E: Into<Fail>> Ctx<T> for Result<T, E> {
    fn ctx(self, what: &str) -> Res<T> {
        self.map_err(|e| match e.into() {
            Fail::Msg(m) if !m.starts_with("La clé") => Fail::Msg(format!("{what} : {m}")),
            f => f,
        })
    }
}
