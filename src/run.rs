//! Déroulé complet d'une préparation de clé.
use crate::{
    disk::{PartSpec, Platform},
    image::{inspect, sniff, ImageInfo, Kind},
    io::{self, Entry, Ui},
    job::{fail, Ctx, Fs, Job, Res, Scheme, Step},
    unattend,
};
use std::{fs, path::Path};

const FAT_MAX: u64 = u32::MAX as u64;
const BOOT_PART: u64 = 2 << 30;

/// Identifie une image choisie par l'utilisateur.
pub fn classify(p: &dyn Platform, path: &Path) -> Res<ImageInfo> {
    let (kind, size) = sniff(path)?;
    let kind = match kind { Some(k) => k, None => inspect(p.mount(path)?.root())? };
    Ok(ImageInfo { kind, size })
}

/// Tout ce qui peut être refusé sans toucher à la clé.
pub fn check(p: &dyn Platform, j: &Job) -> Res<()> {
    let raw = matches!(&j.image, Some(i) if i.info.kind == Kind::Raw);
    let win = matches!(&j.image, Some(i) if i.info.kind != Kind::Raw);
    if !p.drives()?.iter().any(|d| d.same_device(&j.drive)) {
        return fail("La clé choisie n’est plus branchée. Vérifiez la sélection, puis recommencez.");
    }
    if let Some(i) = &j.image {
        if p.disk_of(&i.path) == Some(j.drive.number) { return fail("L’image se trouve sur la clé à effacer. Copiez-la d’abord sur votre PC."); }
        if fs::metadata(&i.path).ctx("Ouverture de l’image")?.len() != i.info.size { return fail("Le fichier image a changé depuis sa sélection. Choisissez-le de nouveau."); }
        if i.info.size > j.drive.size {
            return fail(format!("L’image fait {:.1} Go et la clé seulement {:.1} Go.", i.info.size as f64 / 1e9, j.drive.size as f64 / 1e9));
        }
    }
    if raw { return Ok(()); }
    if j.scheme == Scheme::Mbr && j.drive.size > 2 << 40 { return fail("MBR est limité à 2 To. Choisissez GPT."); }
    if j.label.chars().count() > j.fs.max_label() { return fail(format!("Le nom de la clé est limité à {} caractères en {}.", j.fs.max_label(), j.fs.name())); }
    if j.label.chars().any(|c| c.is_control() || "*?/\\|.,;:+=[]<>\"".contains(c)) { return fail("Le nom de la clé contient un caractère interdit."); }
    if j.fs == Fs::Fat32 && !j.label.is_ascii() { return fail("En FAT32, le nom de la clé ne peut pas contenir d’accent."); }
    if win {
        if j.fs == Fs::ExFat { return fail("Un PC ne démarre pas l’installation de Windows en exFAT. Choisissez FAT32 ou NTFS."); }
        if let Some(u) = &j.unattend.local_user { unattend::check_user(u).or_else(fail)?; }
    }
    Ok(())
}

pub fn run(p: &dyn Platform, j: &Job, ui: Ui) -> Res<()> {
    p.keep_awake(true);
    let r = go(p, j, ui);
    p.keep_awake(false);
    r
}

fn go(p: &dyn Platform, j: &Job, ui: Ui) -> Res<()> {
    check(p, j)?;
    // Une image Windows est montée et contrôlée avant d'effacer quoi que ce soit.
    let win = match &j.image {
        Some(i) => match &i.info.kind {
            Kind::Windows { arch, lang } => {
                let m = p.mount(&i.path)?;
                let list = io::tree(m.root())?;
                let need: u64 = list.iter().map(|e| e.size).sum::<u64>() + (64 << 20) + if j.fs == Fs::Ntfs { BOOT_PART } else { 0 };
                if need > j.drive.size { return fail(format!("Il faut une clé d’au moins {:.0} Go pour cette image.", (need as f64 / 1e9).ceil())); }
                let (wim, list): (Vec<_>, Vec<_>) = list.into_iter().partition(|e| j.fs == Fs::Fat32 && e.size > FAT_MAX && low(e) == "sources/install.wim");
                if j.fs == Fs::Fat32 {
                    if let Some(e) = list.iter().find(|e| e.size > FAT_MAX) {
                        return fail(format!("{} dépasse 4 Go, la limite de FAT32. Choisissez NTFS.", e.rel.display()));
                    }
                }
                Some((m, list, wim.into_iter().next(), unattend::xml(&j.unattend, *arch, lang.as_deref())))
            }
            Kind::Raw => None,
        },
        None => None,
    };
    ui.check()?;
    let sector = j.drive.sector as usize;
    let mut d = p.open(&j.drive)?;

    if j.bad_blocks { ui.step(Step::BadBlocks)?; io::bad_blocks(&mut *d, j.drive.size, ui)?; }

    if let (Some(i), None) = (&j.image, &win) {
        ui.step(Step::Copy)?;
        let mut src = fs::File::open(&i.path).ctx("Ouverture de l’image")?;
        io::raw_copy(&mut src, i.info.size, &mut *d, sector, ui)?;
        if j.verify {
            ui.step(Step::Verify)?;
            let mut src = fs::File::open(&i.path).ctx("Ouverture de l’image")?;
            io::raw_verify(&mut src, i.info.size, &mut *d, sector, ui)?;
        }
        ui.step(Step::Finish)?;
        return d.flush_volumes();
    }

    if !j.quick { ui.step(Step::Erase)?; io::zero(&mut *d, j.drive.size, ui)?; }
    ui.step(Step::Format)?;
    let dual = win.is_some() && j.fs == Fs::Ntfs;
    let main = PartSpec { size: None, fs: j.fs };
    if dual { d.partition(j.scheme, &[PartSpec { size: Some(BOOT_PART), fs: Fs::Fat32 }, main])? } else { d.partition(j.scheme, &[main])? }
    let mut roots = vec![];
    if dual { roots.push(d.format(0, None, "BOOT")?) }
    roots.push(d.format(dual as usize, j.cluster, &j.label)?);

    if let Some((m, list, wim, xml)) = win {
        let mut jobs: Vec<(&Path, Vec<Entry>)> = vec![(roots.last().unwrap(), list.clone())];
        if dual {
            let boot = list.iter().filter(|e| { let l = low(e); !l.starts_with("sources/") || l == "sources/boot.wim" }).cloned().collect();
            jobs.insert(0, (&roots[0], boot));
        }
        let total: u64 = jobs.iter().flat_map(|(_, l)| l).map(|e| e.size).sum();
        ui.step(Step::Copy)?;
        let mut base = 0;
        for (dst, l) in &jobs {
            io::copy_files(m.root(), dst, l, base, total, ui)?;
            base += l.iter().map(|e| e.size).sum::<u64>();
            if let Some(x) = &xml { fs::write(dst.join("autounattend.xml"), x).ctx("Écriture des réglages Windows")? }
        }
        if let Some(w) = &wim {
            ui.step(Step::Split)?;
            p.split_wim(&m.root().join(&w.rel), &roots[0].join("sources").join("install.swm"), ui)?;
        }
        if j.verify {
            ui.step(Step::Verify)?;
            d.flush_volumes()?;
            let mut base = 0;
            for (dst, l) in &jobs {
                io::verify_files(m.root(), dst, l, base, total, ui)?;
                base += l.iter().map(|e| e.size).sum::<u64>();
            }
        }
    }
    ui.step(Step::Finish)?;
    d.flush_volumes()
}

/// Chemin relatif normalisé, pour comparer sans se soucier de la casse ni des séparateurs.
fn low(e: &Entry) -> String { e.rel.to_string_lossy().replace('\\', "/").to_lowercase() }
