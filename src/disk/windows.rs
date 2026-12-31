//! Accès réel aux disques par Win32.
use super::*;
use crate::{fat32, io::Buf, job::{fail, Ctx}};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    mem::{size_of, zeroed},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle, process::CommandExt},
    process::{Command, Stdio},
    ptr::{null, null_mut},
    sync::mpsc,
    thread::sleep,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE},
    Globalization::{GetUserDefaultLocaleName, LocaleNameToLCID},
    Storage::{FileSystem::*, Vhd::*},
    System::{Com::CoCreateGuid, Ioctl::*, Power::*, SystemInformation::GetWindowsDirectoryW, Time::GetDynamicTimeZoneInformation, IO::DeviceIoControl},
    UI::Input::KeyboardAndMouse::GetKeyboardLayoutNameW,
};

const RW: u32 = 0xC000_0000;
const SHARE: u32 = 7;
const NO_WINDOW: u32 = 0x0800_0000;
const MIB: u64 = 1 << 20;

fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> { s.as_ref().encode_wide().chain([0]).collect() }
fn text(w: &[u16]) -> String { String::from_utf16_lossy(&w[..w.iter().position(|c| *c == 0).unwrap_or(w.len())]) }

fn open_dev(path: &str, access: u32, flags: u32) -> io::Result<File> {
    OpenOptions::new().access_mode(access).share_mode(SHARE).custom_flags(flags).open(path)
}

fn ioctl_raw(f: &File, code: u32, input: *const u8, in_len: usize, out: *mut u8, out_len: usize) -> io::Result<u32> {
    let mut n = 0;
    // SAFETY : les pointeurs et longueurs viennent de valeurs vivantes chez l'appelant.
    let ok = unsafe { DeviceIoControl(f.as_raw_handle() as HANDLE, code, input.cast(), in_len as u32, out.cast(), out_len as u32, &mut n, null_mut()) };
    if ok == 0 { Err(io::Error::last_os_error()) } else { Ok(n) }
}
fn ctl(f: &File, code: u32) -> io::Result<()> { ioctl_raw(f, code, null(), 0, null_mut(), 0).map(drop) }
fn set<T>(f: &File, code: u32, v: &T) -> io::Result<()> { ioctl_raw(f, code, (v as *const T).cast(), size_of::<T>(), null_mut(), 0).map(drop) }
/// Tampon aligné sur 8 octets, pour y lire des structures.
fn get(f: &File, code: u32, input: &[u32]) -> io::Result<Vec<u64>> {
    let mut b = vec![0u64; 512];
    ioctl_raw(f, code, input.as_ptr().cast(), input.len() * 4, b.as_mut_ptr().cast(), b.len() * 8)?;
    Ok(b)
}

fn device_number(f: &File) -> Option<(u32, u32)> {
    let b = get(f, IOCTL_STORAGE_GET_DEVICE_NUMBER, &[]).ok()?;
    // SAFETY : tampon aligné, plus grand que la structure, rempli par le pilote.
    let d = unsafe { &*b.as_ptr().cast::<STORAGE_DEVICE_NUMBER>() };
    Some((d.DeviceType, d.DeviceNumber))
}

struct Volume { guid: String, kind: u32, disk: u32, offset: u64, letters: Vec<char> }

impl Volume {
    /// Chemin de périphérique, sans barre finale.
    fn device(&self) -> &str { self.guid.trim_end_matches('\\') }
}

fn volumes() -> Vec<Volume> {
    let mut out = vec![];
    let mut name = [0u16; 260];
    // SAFETY : tampons de taille annoncée ; le handle d'énumération est refermé.
    unsafe {
        let h = FindFirstVolumeW(name.as_mut_ptr(), 260);
        if h == INVALID_HANDLE_VALUE { return out; }
        loop {
            let guid = text(&name);
            if let Some(v) = volume(guid) { out.push(v) }
            if FindNextVolumeW(h, name.as_mut_ptr(), 260) == 0 { break }
        }
        FindVolumeClose(h);
    }
    out
}

fn volume(guid: String) -> Option<Volume> {
    let f = open_dev(guid.trim_end_matches('\\'), 0, 0).ok()?;
    let (kind, mut disk) = device_number(&f)?;
    let mut offset = 0;
    if let Ok(b) = get(&f, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, &[]) {
        // SAFETY : voir device_number.
        let e = unsafe { &*b.as_ptr().cast::<VOLUME_DISK_EXTENTS>() };
        if e.NumberOfDiskExtents > 0 { disk = e.Extents[0].DiskNumber; offset = e.Extents[0].StartingOffset as u64; }
    }
    let mut names = [0u16; 512];
    let mut n = 0;
    let g = wide(&guid);
    // SAFETY : tampon de 512 unités annoncé comme tel.
    unsafe { GetVolumePathNamesForVolumeNameW(g.as_ptr(), names.as_mut_ptr(), 512, &mut n) };
    let letters = names.split(|c| *c == 0).map(text).filter(|s| s.len() == 3 && s.ends_with(":\\")).filter_map(|s| s.chars().next()).collect();
    Some(Volume { guid, kind, disk, offset, letters })
}

fn letter_of(p: &Path) -> Option<char> {
    use std::path::{Component, Prefix};
    match p.components().next()? {
        Component::Prefix(x) => match x.kind() { Prefix::Disk(c) | Prefix::VerbatimDisk(c) => Some(c as char), _ => None },
        _ => None,
    }
}
fn disk_of_letter(c: char) -> Option<u32> {
    let (kind, n) = device_number(&open_dev(&format!(r"\\.\{c}:"), 0, 0).ok()?)?;
    (kind == FILE_DEVICE_DISK).then_some(n)
}

fn describe(n: u32, vols: &[Volume], vhd: bool) -> Option<Drive> {
    let f = open_dev(&format!(r"\\.\PhysicalDrive{n}"), 0, 0).ok()?;
    let b = get(&f, IOCTL_STORAGE_QUERY_PROPERTY, &[0, 0, 0]).ok()?;
    // SAFETY : tampon aligné et assez grand.
    let d = unsafe { &*b.as_ptr().cast::<STORAGE_DEVICE_DESCRIPTOR>() };
    let removable = [BusTypeUsb, BusTypeSd, BusTypeMmc].contains(&d.BusType) && d.RemovableMedia;
    if !(removable || vhd && d.BusType == BusTypeFileBackedVirtual) { return None; }
    // SAFETY : vue en octets du même tampon.
    let bytes = unsafe { std::slice::from_raw_parts(b.as_ptr().cast::<u8>(), b.len() * 8) };
    let at = |o: u32| match bytes.get(o as usize..) {
        Some(s) if o > 0 => String::from_utf8_lossy(&s[..s.iter().position(|c| *c == 0).unwrap_or(0)]).trim().to_string(),
        _ => String::new(),
    };
    let g = get(&f, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, &[]).ok()?;
    // SAFETY : idem.
    let g = unsafe { &*g.as_ptr().cast::<DISK_GEOMETRY_EX>() };
    if g.DiskSize <= 0 { return None; }
    let letters: Vec<char> = vols.iter().filter(|v| v.kind == FILE_DEVICE_DISK && v.disk == n).flat_map(|v| v.letters.clone()).collect();
    let used = letters.iter().filter_map(|c| {
        let (mut total, mut free) = (0, 0);
        // SAFETY : chemin terminé par zéro, sorties valides.
        let ok = unsafe { GetDiskFreeSpaceExW(wide(format!("{c}:\\")).as_ptr(), null_mut(), &mut total, &mut free) };
        (ok != 0).then(|| total - free)
    }).reduce(|a, b| a + b);
    let model = format!("{} {}", at(d.VendorIdOffset), at(d.ProductIdOffset)).trim().to_string();
    Some(Drive { number: n, model: if model.is_empty() { "Clé USB".into() } else { model }, serial: at(d.SerialNumberOffset),
        size: g.DiskSize as u64, sector: g.Geometry.BytesPerSector, letters, used })
}

/// Disque de Windows, jamais proposé même s'il est amovible.
fn system_disk() -> Option<u32> {
    let mut b = [0u16; 260];
    // SAFETY : taille annoncée.
    unsafe { GetWindowsDirectoryW(b.as_mut_ptr(), 260) };
    disk_of_letter(text(&b).chars().next()?)
}

fn lock(v: &Volume) -> Res<File> {
    let f = open_dev(v.device(), RW, 0).ctx("Accès à la clé")?;
    let end = Instant::now() + Duration::from_secs(6);
    while ctl(&f, FSCTL_LOCK_VOLUME).is_err() {
        if Instant::now() > end { return fail("La clé est utilisée par un autre programme. Fermez les fichiers et dossiers ouverts dessus, puis recommencez."); }
        sleep(Duration::from_millis(250));
    }
    ctl(&f, FSCTL_DISMOUNT_VOLUME).ctx("Démontage de la clé")?;
    Ok(f)
}

struct Key { f: File, drive: Drive, locks: Vec<File>, parts: Vec<(PartSpec, u64, u64)>, used: Vec<usize> }

impl Read for Key { fn read(&mut self, b: &mut [u8]) -> io::Result<usize> { self.f.read(b) } }
impl Write for Key {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> { self.f.write(b) }
    fn flush(&mut self) -> io::Result<()> { self.f.sync_all() }
}
impl Seek for Key { fn seek(&mut self, p: SeekFrom) -> io::Result<u64> { self.f.seek(p) } }

fn guid() -> Res<windows_sys::core::GUID> {
    // SAFETY : GUID est une structure de données simple, remplie par l'appel.
    unsafe {
        let mut g = zeroed();
        if CoCreateGuid(&mut g) < 0 { return fail("Impossible de créer un identifiant de disque."); }
        Ok(g)
    }
}

#[repr(C)]
struct Layout { style: u32, count: u32, u: DRIVE_LAYOUT_INFORMATION_EX_0, parts: [PARTITION_INFORMATION_EX; 4] }

impl Key {
    fn clear(&mut self, at: u64, len: u64) -> io::Result<()> {
        self.f.seek(SeekFrom::Start(at))?;
        self.f.write_all(&Buf::new(len as usize)[..len as usize])
    }

    fn volume(&self, n: usize) -> Res<Volume> {
        let at = self.parts[n].1;
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(v) = volumes().into_iter().find(|v| v.kind == FILE_DEVICE_DISK && v.disk == self.drive.number && v.offset == at) { return Ok(v); }
            if Instant::now() > end { return fail("Windows n’a pas reconnu la nouvelle partition. Débranchez la clé, rebranchez-la et recommencez."); }
            sleep(Duration::from_millis(300));
        }
    }

    fn letter(&self, n: usize) -> Res<char> {
        // Windows attribue souvent une lettre tout seul, avec un léger retard.
        for _ in 0..8 {
            if let Some(c) = self.volume(n)?.letters.first() { return Ok(*c); }
            sleep(Duration::from_millis(250));
        }
        let v = self.volume(n)?;
        // SAFETY : aucun argument.
        let taken = unsafe { GetLogicalDrives() };
        for c in ('D'..='Z').filter(|c| taken >> (*c as u32 - 'A' as u32) & 1 == 0) {
            // SAFETY : chaînes terminées par zéro.
            if unsafe { SetVolumeMountPointW(wide(format!("{c}:\\")).as_ptr(), wide(&v.guid).as_ptr()) } != 0 { return Ok(c); }
        }
        match self.volume(n)?.letters.first() { Some(c) => Ok(*c), None => fail("Aucune lettre de lecteur n’est disponible.") }
    }
}

impl Target for Key {
    fn partition(&mut self, scheme: Scheme, parts: &[PartSpec]) -> Res<()> {
        let what = "Création des partitions";
        self.parts = layout(self.drive.size, parts);
        // Un ancien système de fichiers au même endroit serait remonté par Windows.
        for (_, at, _) in self.parts.clone() { self.clear(at, MIB).ctx(what)? }
        self.locks.clear();
        let style = if scheme == Scheme::Gpt { PARTITION_STYLE_GPT } else { PARTITION_STYLE_MBR };
        let disk_id = guid()?;
        // SAFETY : structures C sans pointeur, toutes les valeurs nulles sont valides.
        let (mut c, mut l): (CREATE_DISK, Layout) = unsafe { (zeroed(), zeroed()) };
        c.PartitionStyle = style;
        l.style = style as u32;
        match scheme {
            Scheme::Gpt => {
                c.Anonymous.Gpt = CREATE_DISK_GPT { DiskId: disk_id, MaxPartitionCount: 128 };
                l.count = self.parts.len() as u32;
                l.u.Gpt = DRIVE_LAYOUT_INFORMATION_GPT { DiskId: disk_id, StartingUsableOffset: MIB as i64, UsableLength: (self.drive.size - 2 * MIB) as i64, MaxPartitionCount: 128 };
            }
            Scheme::Mbr => {
                c.Anonymous.Mbr.Signature = disk_id.data1;
                l.count = 4;
                l.u.Mbr.Signature = disk_id.data1;
            }
        }
        for (n, p) in l.parts.iter_mut().enumerate() {
            p.PartitionStyle = style;
            p.RewritePartition = true;
            let Some((spec, at, len)) = self.parts.get(n) else { continue };
            p.StartingOffset = *at as i64;
            p.PartitionLength = *len as i64;
            p.PartitionNumber = n as u32 + 1;
            match scheme {
                Scheme::Gpt => { p.Anonymous.Gpt = PARTITION_INFORMATION_GPT { PartitionType: PARTITION_BASIC_DATA_GUID, PartitionId: guid()?, Attributes: 0, Name: [0; 36] } }
                Scheme::Mbr => { p.Anonymous.Mbr = PARTITION_INFORMATION_MBR { PartitionType: if spec.fs == Fs::Fat32 { 0x0C } else { 0x07 }, BootIndicator: false, RecognizedPartition: true, HiddenSectors: (at / self.drive.sector as u64) as u32, PartitionId: guid()? } }
            }
        }
        set(&self.f, IOCTL_DISK_CREATE_DISK, &c).ctx(what)?;
        ctl(&self.f, IOCTL_DISK_UPDATE_PROPERTIES).ctx(what)?;
        set(&self.f, IOCTL_DISK_SET_DRIVE_LAYOUT_EX, &l).ctx(what)?;
        ctl(&self.f, IOCTL_DISK_UPDATE_PROPERTIES).ctx(what)
    }

    fn format(&mut self, n: usize, cluster: Option<u32>, label: &str) -> Res<PathBuf> {
        let (spec, at, size) = self.parts[n];
        if spec.fs == Fs::Fat32 {
            let mut v = lock(&self.volume(n)?)?;
            let p = fat32::Params { size, sector: self.drive.sector, hidden: at, cluster, label, serial: guid()?.data1 };
            fat32::format(&mut v, &p).ctx("Formatage")?;
            v.sync_all().ctx("Formatage")?;
            // Second démontage : Windows doit relire le nouveau système de fichiers.
            ctl(&v, FSCTL_DISMOUNT_VOLUME).ctx("Formatage")?;
        }
        let c = self.letter(n)?;
        if spec.fs != Fs::Fat32 {
            let mut cmd = Command::new(system32("format.com"));
            cmd.arg(format!("{c}:")).arg(format!("/FS:{}", spec.fs.name())).arg(format!("/V:{}", if label.is_empty() { "USB" } else { label })).args(["/Q", "/Y"]);
            if let Some(k) = cluster { cmd.arg(format!("/A:{}", if k >= 65536 { "64K".into() } else { k.to_string() })); }
            let o = cmd.stdin(Stdio::null()).creation_flags(NO_WINDOW).output().ctx("Formatage")?;
            if !o.status.success() { return fail(format!("Windows n’a pas pu formater la clé en {} (code {}).", spec.fs.name(), o.status.code().unwrap_or(-1))); }
        }
        let root = PathBuf::from(format!("{c}:\\"));
        let end = Instant::now() + Duration::from_secs(10);
        while std::fs::read_dir(&root).is_err() {
            if Instant::now() > end { return fail("La clé a été formatée, mais Windows n’arrive pas à l’ouvrir."); }
            sleep(Duration::from_millis(250));
        }
        self.used.push(n);
        Ok(root)
    }

    fn flush_volumes(&mut self) -> Res<()> {
        for n in self.used.clone() {
            let v = self.volume(n)?;
            open_dev(v.device(), RW, 0).and_then(|f| f.sync_all()).ctx("Écriture sur la clé")?;
            // Le démontage vide le cache. S'il est refusé (antivirus, explorateur), les données sont déjà écrites.
            let _ = lock(&v);
        }
        self.f.sync_all().ctx("Écriture sur la clé")?;
        self.locks.clear();
        let _ = ctl(&self.f, IOCTL_DISK_UPDATE_PROPERTIES);
        Ok(())
    }
}

/// Image montée en lecture seule ; démontée quand la valeur disparaît.
struct Iso { h: HANDLE, root: PathBuf }
impl Mounted for Iso { fn root(&self) -> &Path { &self.root } }
impl Drop for Iso { fn drop(&mut self) { unsafe { CloseHandle(self.h); } } }

fn system32(exe: &str) -> PathBuf {
    let mut b = [0u16; 260];
    // SAFETY : taille annoncée.
    unsafe { GetWindowsDirectoryW(b.as_mut_ptr(), 260) };
    PathBuf::from(text(&b)).join("System32").join(exe)
}

/// Dernier pourcentage affiché par DISM (« [=== 12.3% === ] »).
fn percent(s: &str) -> Option<f64> {
    let s = &s[..s.rfind('%')?];
    s[s.rfind(|c: char| !c.is_ascii_digit() && c != '.').map_or(0, |i| i + 1)..].parse().ok()
}

pub struct Win;

impl Platform for Win {
    fn drives(&self) -> Res<Vec<Drive>> {
        let vols = volumes();
        let sys = system_disk();
        // Réservé aux essais sur disque virtuel (outils/essai-disque-virtuel.ps1).
        let vhd = std::env::var_os("RUFUS_V2_VHD").is_some();
        Ok((0..64).filter(|n| Some(*n) != sys).filter_map(|n| describe(n, &vols, vhd)).collect())
    }

    fn disk_of(&self, p: &Path) -> Option<u32> { disk_of_letter(letter_of(&p.canonicalize().ok()?)?) }

    fn mount(&self, iso: &Path) -> Res<Box<dyn Mounted>> {
        let what = "Ouverture de l’image";
        let code = |r: u32| if r == 0 { Ok(()) } else { Err(io::Error::from_raw_os_error(r as i32)).ctx(what) };
        let t = VIRTUAL_STORAGE_TYPE { DeviceId: VIRTUAL_STORAGE_TYPE_DEVICE_ISO, VendorId: VIRTUAL_STORAGE_TYPE_VENDOR_MICROSOFT };
        let mut h: HANDLE = null_mut();
        // SAFETY : chemin terminé par zéro, structures vivantes ; Iso referme le handle.
        let mut m = unsafe {
            code(OpenVirtualDisk(&t, wide(iso).as_ptr(), VIRTUAL_DISK_ACCESS_READ, 0, null(), &mut h) as u32)?;
            let m = Iso { h, root: PathBuf::new() };
            code(AttachVirtualDisk(h, null_mut(), ATTACH_VIRTUAL_DISK_FLAG_READ_ONLY, 0, null(), null()) as u32)?;
            m
        };
        let mut b = [0u16; 260];
        let mut n = (b.len() * 2) as u32;
        // SAFETY : taille du tampon en octets.
        code(unsafe { GetVirtualDiskPhysicalPath(h, &mut n, b.as_mut_ptr()) } as u32)?;
        let num: u32 = text(&b).trim_start_matches(|c: char| !c.is_ascii_digit()).parse().unwrap_or(u32::MAX);
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            if let Some(v) = volumes().into_iter().find(|v| v.kind == FILE_DEVICE_CD_ROM && v.disk == num) {
                m.root = match v.letters.first() { Some(c) => format!("{c}:\\").into(), None => PathBuf::from(&v.guid) };
                if std::fs::read_dir(&m.root).is_ok() { return Ok(Box::new(m)); }
            }
            if Instant::now() > end { return fail("Windows n’arrive pas à lire cette image. Le fichier est peut-être abîmé."); }
            sleep(Duration::from_millis(250));
        }
    }

    fn open(&self, d: &Drive) -> Res<Box<dyn Target>> {
        let locks = volumes().iter().filter(|v| v.kind == FILE_DEVICE_DISK && v.disk == d.number).map(lock).collect::<Res<Vec<_>>>()?;
        let f = open_dev(&format!(r"\\.\PhysicalDrive{}", d.number), RW, FILE_FLAG_NO_BUFFERING | FILE_FLAG_WRITE_THROUGH).ctx("Accès à la clé")?;
        // Le numéro de disque a pu changer de main pendant le verrouillage.
        if !self.drives()?.iter().any(|x| x.same_device(d)) { return fail("La clé choisie n’est plus branchée."); }
        let mut k = Key { f, drive: d.clone(), locks, parts: vec![], used: vec![] };
        let what = "Effacement de la clé (est-elle protégée en écriture ?)";
        k.clear(0, MIB).ctx(what)?;
        k.clear(d.size / MIB * MIB - MIB, MIB + d.size % MIB).ctx(what)?;
        let _ = ctl(&k.f, IOCTL_DISK_DELETE_DRIVE_LAYOUT);
        let _ = ctl(&k.f, IOCTL_DISK_UPDATE_PROPERTIES);
        Ok(Box::new(k))
    }

    fn split_wim(&self, wim: &Path, swm: &Path, ui: Ui) -> Res<()> {
        let arg = |k: &str, p: &Path| { let mut s = std::ffi::OsString::from(k); s.push(p); s };
        let mut c = Command::new(system32("Dism.exe"))
            .args(["/English", "/Split-Image", "/FileSize:3800", "/CheckIntegrity"])
            .arg(arg("/ImageFile:", wim)).arg(arg("/SWMFile:", swm))
            .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).creation_flags(NO_WINDOW).spawn().ctx("Lancement de DISM")?;
        let mut out = c.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut b = [0; 256];
            while let Ok(n @ 1..) = out.read(&mut b) { if tx.send(String::from_utf8_lossy(&b[..n]).into_owned()).is_err() { return } }
        });
        let mut log = String::new();
        loop {
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(s) => log += &s,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(_) => break,
            }
            let size = std::fs::metadata(wim).map_or(0, |m| m.len());
            let p = (percent(&log).unwrap_or(0.0) / 100.0).min(1.0);
            if let Err(e) = ui.at((size as f64 * p) as u64, size) { let _ = c.kill(); let _ = c.wait(); return Err(e); }
        }
        let st = c.wait().ctx("Découpage de install.wim")?;
        if !st.success() {
            let line = log.lines().map(str::trim).find(|l| l.starts_with("Error")).unwrap_or("").to_string();
            return fail(format!("Windows n’a pas pu découper install.wim. {line} Essayez NTFS."));
        }
        Ok(())
    }

    fn locale(&self) -> Option<Locale> {
        let (mut n, mut k) = ([0u16; 85], [0u16; 9]);
        // SAFETY : tampons aux tailles documentées.
        unsafe {
            if GetUserDefaultLocaleName(n.as_mut_ptr(), 85) == 0 || GetKeyboardLayoutNameW(k.as_mut_ptr()) == 0 { return None; }
            let mut tz = zeroed();
            GetDynamicTimeZoneInformation(&mut tz);
            let (lcid, klid) = (LocaleNameToLCID(n.as_ptr(), 0) & 0xFFFF, text(&k).to_lowercase());
            let lang = if lcid == 0x1000 || lcid == 0 { klid.get(4..)?.to_string() } else { format!("{lcid:04x}") };
            Some(Locale { name: text(&n), keyboard: format!("{lang}:{klid}"), timezone: text(&tz.TimeZoneKeyName) })
        }
    }

    fn keep_awake(&self, on: bool) {
        // SAFETY : aucun pointeur.
        unsafe { SetThreadExecutionState(if on { ES_CONTINUOUS | ES_SYSTEM_REQUIRED } else { ES_CONTINUOUS }) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dism_percent() {
        assert_eq!(percent("\r[==   3.0%   ]\r[===  12.5%   "), Some(12.5));
        assert_eq!(percent("Deployment Image Servicing"), None);
    }
    #[test]
    fn layout_struct_matches_windows() {
        assert_eq!(std::mem::offset_of!(Layout, parts), std::mem::offset_of!(DRIVE_LAYOUT_INFORMATION_EX, PartitionEntry));
        assert_eq!(size_of::<Layout>(), 48 + 4 * 144);
    }
    #[test]
    fn queries_do_not_crash() {
        Win.drives().unwrap();
        let l = Win.locale().unwrap();
        assert!(l.keyboard.len() == 13 && l.keyboard.as_bytes()[4] == b':', "{l:?}");
        assert_eq!(letter_of(Path::new(r"\\?\C:\a")), Some('C'));
    }
}
