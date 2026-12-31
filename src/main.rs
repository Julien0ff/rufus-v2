#![cfg_attr(windows, windows_subsystem = "windows")]
use rufus_v2::{
    disk::{platform, Platform},
    image::Kind,
    io::Ui,
    job::*,
    run,
    unattend::{check_user, Unattend},
};
use slint::{ComponentHandle, ModelRc, SharedString, Timer, TimerMode, VecModel, Weak};
use std::{
    path::PathBuf,
    sync::{atomic::{AtomicBool, Ordering::Relaxed}, Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

slint::include_modules!();

#[derive(Default)]
struct State { drives: Vec<Drive>, image: Option<Image>, scanning: bool }
type Shared = Arc<Mutex<State>>;

fn go(n: u64) -> String { format!("{:.1} Go", n as f64 / 1e9).replace('.', ",") }

fn drive_name(d: &Drive) -> String {
    let l: Vec<String> = d.letters.iter().map(|c| format!("{c}:")).collect();
    format!("{}{}, {:.0} Go", d.model, if l.is_empty() { String::new() } else { format!(" ({})", l.join(" ")) }, d.size as f64 / 1e9)
}

fn set_drives(app: &App, st: &Shared, new: Vec<Drive>) {
    let mut s = st.lock().unwrap();
    if s.drives == new { return; }
    let old = s.drives.get(app.get_drive() as usize).cloned();
    let sel = old.as_ref().and_then(|o| new.iter().position(|d| d.same_device(o)));
    // La clé visée a disparu ou changé : la confirmation affichée n'est plus valable.
    if sel.is_none() { app.set_confirming(false) }
    app.set_drives(ModelRc::new(VecModel::from_iter(new.iter().map(|d| SharedString::from(drive_name(d))))));
    app.set_drive(sel.unwrap_or(0) as i32);
    s.drives = new;
}

fn scan(p: &Arc<dyn Platform>, st: &Shared, w: Weak<App>) {
    if std::mem::replace(&mut st.lock().unwrap().scanning, true) { return; }
    let (p, st) = (p.clone(), st.clone());
    thread::spawn(move || {
        let r = p.drives().unwrap_or_default();
        st.lock().unwrap().scanning = false;
        let _ = w.upgrade_in_event_loop(move |a| if !a.get_busy() { set_drives(&a, &st, r) });
    });
}

fn load(p: &Arc<dyn Platform>, st: &Shared, app: &App, path: PathBuf) {
    app.set_loading(true);
    app.set_notice(0);
    let (p, st, w) = (p.clone(), st.clone(), app.as_weak());
    thread::spawn(move || {
        let r = run::classify(&*p, &path);
        let _ = w.upgrade_in_event_loop(move |a| {
            a.set_loading(false);
            match r {
                Ok(info) => {
                    let win = info.kind != Kind::Raw;
                    a.set_image_name(path.file_name().unwrap_or_default().to_string_lossy().as_ref().into());
                    a.set_image_detail(format!("{}, {}", if win { "Windows" } else { "Copie directe" }, go(info.size)).into());
                    a.set_kind(if win { 2 } else { 1 });
                    a.set_scheme(0);
                    a.set_fs(0);
                    a.set_cluster(0);
                    if win { a.set_label("WINDOWS".into()) }
                    st.lock().unwrap().image = Some(Image { path, info });
                }
                Err(e) => { a.set_notice_text(e.to_string().into()); a.set_notice(2) }
            }
        });
    });
}

fn job(a: &App, s: &State, p: &dyn Platform) -> Option<Job> {
    Some(Job {
        drive: s.drives.get(a.get_drive() as usize)?.clone(),
        image: s.image.clone(),
        scheme: if a.get_scheme() == 1 { Scheme::Mbr } else { Scheme::Gpt },
        fs: match a.get_fs() { 1 => Fs::Ntfs, 2 => Fs::ExFat, _ => Fs::Fat32 },
        cluster: match a.get_cluster() { n @ 1.. => Some(2048 << n), _ => None },
        label: a.get_label().trim().into(),
        quick: a.get_quick(),
        verify: a.get_verify(),
        bad_blocks: a.get_bad_blocks(),
        unattend: Unattend {
            local_user: a.get_local_account().then(|| a.get_user().trim().into()),
            bypass_tpm: a.get_bypass_tpm(),
            locale: if a.get_same_locale() { p.locale() } else { None },
            no_telemetry: a.get_no_telemetry(),
            no_bitlocker: a.get_no_bitlocker(),
        },
    })
}

fn status(step: Step, done: u64, total: u64, since: Duration) -> String {
    if total == 0 { return format!("{}…", step.text()); }
    let pct = (done as f64 / total as f64 * 100.0) as u32;
    let s = since.as_secs_f64();
    if s < 1.5 || done == 0 { return format!("{}, {pct} %", step.text()); }
    let left = ((total - done) as f64 / (done as f64 / s)).ceil() as u64;
    let left = if left >= 3600 { format!("{} h {:02}", left / 3600, left % 3600 / 60) } else if left >= 60 { format!("{} min {:02} s", left / 60, left % 60) } else { format!("{left} s") };
    format!("{}, {pct} %, {:.0} Mo/s, reste {left}", step.text(), done as f64 / s / 1e6)
}

fn launch(a: &App, p: &Arc<dyn Platform>, j: Job, cancel: &Arc<AtomicBool>) {
    cancel.store(false, Relaxed);
    a.set_confirming(false);
    a.set_notice(0);
    a.set_progress(0.0);
    a.set_status("Préparation…".into());
    a.set_busy(true);
    let (p, c, w) = (p.clone(), cancel.clone(), a.as_weak());
    thread::spawn(move || {
        let t = Mutex::new((Step::Format, Instant::now(), Instant::now()));
        let sink = |e: Event| {
            let mut t = t.lock().unwrap();
            let (done, total) = match e {
                Event::Step(s) => { *t = (s, Instant::now(), Instant::now()); (0, 0) }
                Event::Progress(d, n) => { if t.2.elapsed() < Duration::from_millis(120) && d < n { return } t.2 = Instant::now(); (d, n) }
            };
            let text = status(t.0, done, total, t.1.elapsed());
            let _ = w.upgrade_in_event_loop(move |a| { a.set_progress(if total == 0 { 0.0 } else { done as f32 / total as f32 }); a.set_status(text.into()) });
        };
        let r = run::run(&*p, &j, Ui { cancel: &c, sink: &sink });
        let _ = w.upgrade_in_event_loop(move |a| {
            a.set_busy(false);
            a.set_status("Prêt".into());
            let (n, m) = match r {
                Ok(()) if j.image.is_none() => (1, "La clé est formatée.".into()),
                Ok(()) => (1, "La clé est prête, vous pouvez la retirer. Pour démarrer dessus, ouvrez le menu de démarrage du PC (souvent F12, F11, F8 ou Échap).".into()),
                Err(Fail::Cancelled) => (2, "Annulé. Le contenu de la clé est incomplet : relancez l’opération ou reformatez-la.".into()),
                Err(e) => (2, e.to_string()),
            };
            a.set_notice_text(m.into());
            a.set_notice(n);
        });
    });
}

fn main() -> Result<(), slint::PlatformError> {
    let p: Arc<dyn Platform> = Arc::new(platform());
    let arg = std::env::args_os().nth(1);
    if arg.as_deref() == Some("--liste".as_ref()) {
        for d in p.drives().unwrap_or_default() { println!("{} : {}", d.number, drive_name(&d)) }
        return Ok(());
    }
    let app = App::new()?;
    let st = Shared::default();
    let cancel = Arc::new(AtomicBool::new(false));
    let pending: Arc<Mutex<Option<Job>>> = Default::default();
    app.set_status("Prêt".into());
    app.set_fs(2);
    app.set_scheme(1);
    app.set_label("CLE USB".into());
    let user = std::env::var("USERNAME").ok().filter(|u| check_user(u).is_ok()).unwrap_or("Utilisateur".into());
    app.set_user(user.into());

    scan(&p, &st, app.as_weak());
    if let Some(a) = arg { load(&p, &st, &app, a.into()) }
    let timer = Timer::default();
    timer.start(TimerMode::Repeated, Duration::from_secs(2), {
        let (p, st, w) = (p.clone(), st.clone(), app.as_weak());
        move || if w.upgrade().is_some_and(|a| !a.get_busy()) { scan(&p, &st, w.clone()) }
    });

    app.on_browse({
        let (p, st, w) = (p.clone(), st.clone(), app.as_weak());
        move || {
            #[cfg(windows)]
            if let Some(f) = rfd::FileDialog::new().set_title("Choisir une image").add_filter("Images de disque", &["iso", "img"]).add_filter("Tous les fichiers", &["*"]).pick_file() { load(&p, &st, &w.unwrap(), f) }
            #[cfg(not(windows))]
            let _ = (&p, &st, &w);
        }
    });
    app.on_clear_image({
        let (st, w) = (st.clone(), app.as_weak());
        move || {
            st.lock().unwrap().image = None;
            let a = w.unwrap();
            a.set_image_name("".into());
            a.set_image_detail("".into());
            a.set_kind(0);
            a.set_scheme(1);
            a.set_fs(2);
            a.set_label("CLE USB".into());
        }
    });
    app.on_start({
        let (p, st, w, pending) = (p.clone(), st.clone(), app.as_weak(), pending.clone());
        move || {
            let a = w.unwrap();
            let Some(j) = job(&a, &st.lock().unwrap(), &*p) else { return };
            if let Err(e) = run::check(&*p, &j) { a.set_notice_text(e.to_string().into()); a.set_notice(2); return; }
            a.set_confirm_title(format!("Effacer {} ?", drive_name(&j.drive)).into());
            a.set_confirm_text(match j.drive.used {
                Some(u) if u > 100_000_000 => format!("{} de données seront définitivement supprimées.", go(u)),
                _ => "Tout son contenu sera définitivement supprimé.".into(),
            }.into());
            a.set_notice(0);
            *pending.lock().unwrap() = Some(j);
            a.set_confirming(true);
        }
    });
    app.on_confirmed({
        let (p, w, cancel) = (p.clone(), app.as_weak(), cancel.clone());
        // Le travail lancé est exactement celui qui a été confirmé.
        move || if let Some(j) = pending.lock().unwrap().take() { launch(&w.unwrap(), &p, j, &cancel) }
    });
    app.on_cancel({
        let (w, cancel) = (app.as_weak(), cancel.clone());
        move || { cancel.store(true, Relaxed); w.unwrap().set_status("Annulation…".into()) }
    });
    app.on_quit(|| { let _ = slint::quit_event_loop(); });
    app.window().on_close_requested({
        let w = app.as_weak();
        move || {
            let a = w.unwrap();
            if !a.get_busy() { return slint::CloseRequestResponse::HideWindow; }
            a.set_notice_text("Une écriture est en cours. Annulez-la avant de fermer.".into());
            a.set_notice(2);
            slint::CloseRequestResponse::KeepWindowShown
        }
    });
    app.run()
}
