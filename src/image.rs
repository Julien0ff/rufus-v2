//! Reconnaître une image : à copier telle quelle, ou installation de Windows.
use crate::job::{fail, Ctx, Res};
use std::{fs, io::Read, path::Path};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arch { X64, Arm64, X86 }

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Image hybride (Linux, .img) copiée octet par octet.
    Raw,
    Windows { arch: Arch, lang: Option<String> },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageInfo { pub kind: Kind, pub size: u64 }

/// `Some` si l'image démarre après une copie directe, `None` s'il faut regarder dedans.
pub fn sniff(path: &Path) -> Res<(Option<Kind>, u64)> {
    let mut f = fs::File::open(path).ctx("Ouverture de l’image")?;
    let size = f.metadata()?.len();
    let mut b = [0u8; 512];
    if size < 1 << 20 || f.read_exact(&mut b).is_err() { return fail("Ce fichier est trop petit pour être une image de disque."); }
    let signed = b[510..] == [0x55, 0xAA];
    let part = (0..4).any(|n| b[446 + n * 16 + 4] != 0);
    let img = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("img"));
    Ok(((signed && (part || img)).then_some(Kind::Raw), size))
}

/// Examine le contenu d'une image montée.
pub fn inspect(root: &Path) -> Res<Kind> {
    let has = |p: &str| root.join(p).is_file();
    if !has("sources/boot.wim") || !["wim", "esd", "swm"].iter().any(|e| has(&format!("sources/install.{e}"))) {
        return fail("Cette image n’est ni une installation de Windows, ni une image Linux démarrable par USB.");
    }
    let arch = if has("efi/boot/bootx64.efi") { Arch::X64 }
        else if has("efi/boot/bootaa64.efi") { Arch::Arm64 }
        else if has("efi/boot/bootia32.efi") { Arch::X86 }
        else { return fail("Cette version de Windows ne démarre pas en UEFI. Il faut Windows 8 ou plus récent."); };
    let lang = fs::read(root.join("sources/lang.ini")).ok().and_then(|b| lang_ini(&b));
    Ok(Kind::Windows { arch, lang })
}

fn lang_ini(b: &[u8]) -> Option<String> {
    let text = if b.starts_with(&[0xFF, 0xFE]) {
        String::from_utf16_lossy(&b[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
    } else { String::from_utf8_lossy(b).into_owned() };
    let mut lines = text.lines().map(str::trim).skip_while(|l| !l.eq_ignore_ascii_case("[Available UI Languages]"));
    lines.next()?;
    let l = lines.next()?.split('=').next()?.trim().to_string();
    (l.len() >= 2 && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')).then_some(l)
}

/// Nom court et lisible : « Windows 11 », « Ubuntu 26.04 ».
pub fn title(path: &Path, kind: &Kind) -> String {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let low = stem.to_lowercase().replace([' ', '_', '-'], "");
    if *kind != Kind::Raw {
        return ["11", "10", "8.1"].iter().find(|v| low.contains(&format!("win{v}")) || low.contains(&format!("windows{v}")))
            .map_or("Windows".into(), |v| format!("Windows {v}"));
    }
    let mut words = stem.split([' ', '_', '-']).filter(|w| !w.is_empty());
    let Some(first) = words.next() else { return stem };
    let mut c = first.chars();
    let name: String = c.next().into_iter().flat_map(char::to_uppercase).chain(c).collect();
    match words.find(|w| w.starts_with(|c: char| c.is_ascii_digit())) { Some(v) => format!("{name} {v}"), None => name }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_titles() {
        let w = Kind::Windows { arch: Arch::X64, lang: None };
        for (f, k, t) in [("Win11_25H2_French_x64.iso", &w, "Windows 11"), ("fr-fr_windows_10_pro.iso", &w, "Windows 10"), ("SW_DVD9.iso", &w, "Windows"),
            ("ubuntu-26.04-desktop-amd64.iso", &Kind::Raw, "Ubuntu 26.04"), ("linuxmint-22-cinnamon-64bit.iso", &Kind::Raw, "Linuxmint 22"), ("élan.img", &Kind::Raw, "Élan")] {
            assert_eq!(title(Path::new(f), k), t);
        }
    }

    fn file(name: &str, head: impl Fn(&mut [u8])) -> (tempfile::TempDir, std::path::PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join(name);
        let mut b = vec![0u8; 2 << 20];
        head(&mut b);
        fs::write(&p, b).unwrap();
        (d, p)
    }

    #[test]
    fn hybrid_iso_is_raw() {
        let (_d, p) = file("linux.iso", |b| { b[450] = 0xEF; b[510] = 0x55; b[511] = 0xAA });
        assert_eq!(sniff(&p).unwrap(), (Some(Kind::Raw), 2 << 20));
    }

    #[test]
    fn plain_iso_needs_inspection_and_junk_is_refused() {
        let (d, p) = file("win.iso", |_| {});
        assert_eq!(sniff(&p).unwrap().0, None);
        assert!(inspect(d.path()).is_err());
        let t = d.path().join("vide.iso");
        fs::write(&t, b"x").unwrap();
        assert!(sniff(&t).is_err());
    }

    #[test]
    fn windows_tree_is_recognised() {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir_all(d.path().join("sources")).unwrap();
        fs::create_dir_all(d.path().join("efi/boot")).unwrap();
        for f in ["sources/boot.wim", "sources/install.wim", "efi/boot/bootx64.efi"] { fs::write(d.path().join(f), "x").unwrap() }
        fs::write(d.path().join("sources/lang.ini"), "[Available UI Languages]\r\nfr-FR = 3\r\n\r\n[Fallback Languages]\r\nfr-FR = en-us\r\n").unwrap();
        assert_eq!(inspect(d.path()).unwrap(), Kind::Windows { arch: Arch::X64, lang: Some("fr-FR".into()) });
    }
}
