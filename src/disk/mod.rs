//! Accès au matériel. `run` ne connaît que ces traits.
use crate::{io::{Disk, Ui}, job::{Drive, Fs, Res, Scheme}, unattend::Locale};
use std::path::{Path, PathBuf};

pub mod demo;
#[cfg(windows)]
pub mod windows;

#[cfg(windows)]
pub fn platform() -> impl Platform { windows::Win }
#[cfg(not(windows))]
pub fn platform() -> impl Platform { demo::Demo::sample() }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PartSpec { pub size: Option<u64>, pub fs: Fs }

pub trait Mounted { fn root(&self) -> &Path; }

/// Clé ouverte en exclusivité, déjà vidée de ses partitions.
pub trait Target: Disk {
    fn partition(&mut self, scheme: Scheme, parts: &[PartSpec]) -> Res<()>;
    /// Formate la partition `n` et renvoie son dossier racine.
    fn format(&mut self, n: usize, cluster: Option<u32>, label: &str) -> Res<PathBuf>;
    /// Vide les caches pour que la suite soit relue depuis la clé.
    fn flush_volumes(&mut self) -> Res<()>;
}

pub trait Platform: Send + Sync + 'static {
    fn drives(&self) -> Res<Vec<Drive>>;
    fn disk_of(&self, path: &Path) -> Option<u32>;
    fn mount(&self, iso: &Path) -> Res<Box<dyn Mounted>>;
    /// Verrouille la clé et efface sa table de partitions.
    fn open(&self, drive: &Drive) -> Res<Box<dyn Target>>;
    /// Découpe un `install.wim` en `.swm` de moins de 4 Go.
    fn split_wim(&self, wim: &Path, swm: &Path, ui: Ui) -> Res<()>;
    fn locale(&self) -> Option<Locale>;
    fn keep_awake(&self, _on: bool) {}
}

/// Partitions alignées sur 1 Mio : (spec, début, taille). Garde 1 Mio en fin de disque pour la copie GPT.
pub fn layout(size: u64, parts: &[PartSpec]) -> Vec<(PartSpec, u64, u64)> {
    const M: u64 = 1 << 20;
    let end = size / M * M - M;
    let mut at = M;
    parts.iter().map(|p| {
        let n = p.size.unwrap_or(end - at).min(end - at);
        let r = (*p, at, n);
        at += n;
        r
    }).collect()
}
