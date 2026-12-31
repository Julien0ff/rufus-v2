//! Déroulés complets sur des clés simulées.
use rufus_v2::{disk::{demo::{drive, Demo}, Platform}, image::Kind, io::Ui, job::*, run, unattend::Unattend};
use std::{fs, io::{Read, Seek, SeekFrom}, path::PathBuf, sync::{atomic::AtomicBool, Mutex}};

const GB: u64 = 1 << 30;

struct Bench { _t: tempfile::TempDir, p: Demo, iso: PathBuf }

fn bench() -> Bench {
    let t = tempfile::tempdir().unwrap();
    let p = Demo::new(t.path().join("k"), vec![drive(1, "Clé", 16 * GB, 'E', 5)]);
    Bench { iso: t.path().join("image.iso"), _t: t, p }
}

impl Bench {
    fn windows(&mut self, wim: u64) {
        let d = self._t.path().join("contenu");
        for s in ["sources", "efi/boot", "boot"] { fs::create_dir_all(d.join(s)).unwrap() }
        for (f, b) in [("sources/boot.wim", "boot"), ("efi/boot/bootx64.efi", "efi"), ("bootmgr.efi", "mgr"), ("sources/setup.exe", "setup"), ("setup.exe", "s")] { fs::write(d.join(f), b).unwrap() }
        fs::File::create(d.join("sources/install.wim")).unwrap().set_len(wim).unwrap();
        fs::write(&self.iso, vec![0; 2 << 20]).unwrap();
        self.p.isos.insert(self.iso.clone(), d);
    }
    fn linux(&self) -> Vec<u8> {
        let mut b: Vec<u8> = (0..(9 << 20) + 512).map(|i| (i % 249) as u8).collect();
        b[450] = 0xEF; b[510] = 0x55; b[511] = 0xAA;
        fs::write(&self.iso, &b).unwrap();
        b
    }
    fn job(&self, image: bool, fs: Fs) -> Job {
        let image = image.then(|| Image { path: self.iso.clone(), info: run::classify(&self.p, &self.iso).unwrap() });
        Job { drive: self.p.drives().unwrap()[0].clone(), image, scheme: Scheme::Gpt, fs, cluster: None, label: "TEST".into(), quick: true, verify: true, bad_blocks: false, unattend: Unattend::default() }
    }
    fn run(&self, j: &Job) -> (Res<()>, Vec<Step>) {
        let steps = Mutex::new(vec![]);
        let sink = |e| match e { Event::Step(s) => steps.lock().unwrap().push(s), Event::Progress(a, b) => assert!(a <= b, "{a}/{b}") };
        // Toute étape réellement exécutée doit être prévue, et l'avancement global ne jamais reculer.
        let (all, last, cur) = (Overall::new(j), Mutex::new(0.0f32), Mutex::new(Step::Format));
        let sink = |e| {
            sink(e);
            let mut c = cur.lock().unwrap();
            let p = match e { Event::Step(s) => { *c = s; if s != Step::Split { all.at(s, 0.0) } else { return } } Event::Progress(a, b) if *c != Step::Split => all.at(*c, a as f32 / b.max(1) as f32), _ => return };
            let mut l = last.lock().unwrap();
            assert!(p >= *l && p <= 1.0, "{c:?} {p} < {l}");
            *l = p;
        };
        let r = run::run(&self.p, j, Ui { cancel: &AtomicBool::new(false), sink: &sink });
        (r, steps.into_inner().unwrap())
    }
    fn part(&self, n: u32, f: &str) -> PathBuf { self.p.dir.join(format!("part{n}")).join(f) }
    fn opened(&self) -> u32 { self.p.state.lock().unwrap().opened }
}

#[test]
fn linux_is_copied_exactly() {
    let b = bench();
    let src = b.linux();
    let j = b.job(true, Fs::Fat32);
    assert_eq!(j.image.as_ref().unwrap().info.kind, Kind::Raw);
    let (r, steps) = b.run(&j);
    r.unwrap();
    assert_eq!(steps, [Step::Copy, Step::Verify, Step::Finish]);
    let mut got = vec![0; src.len()];
    fs::File::open(b.p.disk_file(1)).unwrap().read_exact(&mut got).unwrap();
    assert!(got == src);
}

#[test]
fn windows_fat32_splits_big_wim_and_writes_answers() {
    let mut b = bench();
    b.windows(5 * GB);
    let mut j = b.job(true, Fs::Fat32);
    j.unattend = Unattend { local_user: Some("Alex".into()), bypass_tpm: true, ..Default::default() };
    let (r, steps) = b.run(&j);
    r.unwrap();
    assert_eq!(steps, [Step::Format, Step::Copy, Step::Split, Step::Verify, Step::Finish]);
    assert!(b.part(0, "sources/install.swm").exists() && b.part(0, "sources/install2.swm").exists());
    assert!(!b.part(0, "sources/install.wim").exists());
    assert_eq!(fs::read(b.part(0, "efi/boot/bootx64.efi")).unwrap(), b"efi");
    assert!(fs::read_to_string(b.part(0, "autounattend.xml")).unwrap().contains("<Name>Alex</Name>"));
}

#[test]
fn windows_fat32_keeps_small_wim_and_no_answers_file() {
    let mut b = bench();
    b.windows(1000);
    let (r, steps) = b.run(&b.job(true, Fs::Fat32));
    r.unwrap();
    assert!(!steps.contains(&Step::Split));
    assert!(b.part(0, "sources/install.wim").exists() && !b.part(0, "autounattend.xml").exists());
}

#[test]
fn windows_ntfs_gets_a_boot_partition() {
    let mut b = bench();
    b.windows(1000);
    b.run(&b.job(true, Fs::Ntfs)).0.unwrap();
    let s = b.p.state.lock().unwrap();
    assert_eq!(s.parts.iter().map(|p| (p.0.fs, p.1.as_str())).collect::<Vec<_>>(), [(Fs::Fat32, "BOOT"), (Fs::Ntfs, "TEST")]);
    drop(s);
    assert!(b.part(0, "sources/boot.wim").exists() && b.part(0, "efi/boot/bootx64.efi").exists());
    assert!(!b.part(0, "sources/install.wim").exists() && !b.part(0, "sources/setup.exe").exists());
    assert!(b.part(1, "sources/install.wim").exists() && b.part(1, "setup.exe").exists());
}

#[test]
fn plain_format_writes_fat32() {
    let b = bench();
    let (r, steps) = b.run(&b.job(false, Fs::Fat32));
    r.unwrap();
    assert_eq!(steps, [Step::Format, Step::Finish]);
    let mut s = [0; 90];
    let mut f = fs::File::open(b.p.disk_file(1)).unwrap();
    f.seek(SeekFrom::Start(1 << 20)).unwrap();
    f.read_exact(&mut s).unwrap();
    assert_eq!(&s[71..90], b"TEST       FAT32   ");
}

/// Chaque refus doit arriver AVANT l'ouverture (et donc l'effacement) de la clé.
#[test]
fn refusals_never_touch_the_key() {
    let mut b = bench();
    b.linux();
    let ok = b.job(true, Fs::Fat32);

    let mut j = ok.clone(); j.drive.serial = "AUTRE".into();
    assert!(b.run(&j).0.is_err(), "clé remplacée");
    b.p.drives.lock().unwrap()[0].size = 5 << 20;
    let mut j = ok.clone(); j.drive.size = 5 << 20;
    assert!(b.run(&j).0.is_err(), "image trop grande");
    b.p.drives.lock().unwrap()[0].size = 16 * GB;
    b.p.image_disk = Some(1);
    assert!(b.run(&ok).0.is_err(), "image sur la clé");
    b.p.image_disk = None;
    fs::write(&b.iso, vec![0; 3 << 20]).unwrap();
    assert!(b.run(&ok).0.is_err(), "image modifiée");

    for l in ["TROP LONG POUR FAT", "A/B", "ÉTÉ"] {
        let mut j = b.job(false, Fs::Fat32); j.label = l.into();
        assert!(b.run(&j).0.is_err(), "{l}");
    }
    b.windows(20 * GB);
    assert!(b.run(&b.job(true, Fs::Ntfs)).0.is_err(), "contenu trop grand");
    b.windows(1000);
    assert!(b.run(&b.job(true, Fs::ExFat)).0.is_err(), "exFAT");
    let mut j = b.job(true, Fs::Fat32); j.unattend.local_user = Some("a/b".into());
    assert!(b.run(&j).0.is_err(), "utilisateur");
    assert_eq!(b.opened(), 0);
}
