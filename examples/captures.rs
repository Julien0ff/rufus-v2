//! Dessine l'interface dans des images, sans ouvrir de fenêtre : `cargo run --example captures -- DOSSIER`
use slint::{platform::{software_renderer::{MinimalSoftwareWindow, RepaintBufferType}, Platform, PointerEventButton, WindowAdapter, WindowEvent}, ComponentHandle, LogicalPosition, ModelRc, PhysicalSize, Rgb8Pixel, VecModel};
use std::{io::Write, rc::Rc, thread::sleep, time::{Duration, Instant}};

slint::include_modules!();

struct P(Rc<MinimalSoftwareWindow>, Instant);
impl Platform for P {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> { Ok(self.0.clone()) }
    fn duration_since_start(&self) -> Duration { self.1.elapsed() }
}

fn main() {
    let dir = std::env::args().nth(1).expect("dossier");
    let w = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(P(w.clone(), Instant::now()))).unwrap();
    let a = App::new().unwrap();
    a.show().unwrap();
    let size = PhysicalSize::new(440, 540);
    w.set_size(size);
    let draw = || {
        let mut px = vec![Rgb8Pixel::default(); (size.width * size.height) as usize];
        // Laisse finir les animations.
        for _ in 0..2 {
            slint::platform::update_timers_and_animations();
            w.request_redraw();
            w.draw_if_needed(|r| { r.render(&mut px, size.width as usize); });
            sleep(Duration::from_millis(300));
        }
        slint::platform::update_timers_and_animations();
        w.request_redraw();
        w.draw_if_needed(|r| { r.render(&mut px, size.width as usize); });
        px
    };
    let shot = |name: &str| {
        let px = draw();
        let mut f = std::fs::File::create(format!("{dir}/{name}.ppm")).unwrap();
        write!(f, "P6 {} {} 255\n", size.width, size.height).unwrap();
        f.write_all(&px.iter().flat_map(|p| [p.r, p.g, p.b]).collect::<Vec<_>>()).unwrap();
    };
    let click = |x: f32, y: f32| {
        let position = LogicalPosition::new(x, y);
        for e in [WindowEvent::PointerMoved { position }, WindowEvent::PointerPressed { position, button: PointerEventButton::Left },
            WindowEvent::PointerReleased { position, button: PointerEventButton::Left }, WindowEvent::PointerExited] { a.window().dispatch_event(e) }
        draw();
    };
    a.set_fs(2);
    a.set_scheme(1);
    a.set_label("CLE USB".into());
    a.set_user("Utilisateur".into());
    shot("01-sans-cle");
    a.set_drives(ModelRc::new(VecModel::from(vec![
        KeyItem { name: "SanDisk Ultra".into(), detail: "62 Go, 41,2 Go seront effacés".into() },
        KeyItem { name: "Kingston DataTraveler".into(), detail: "31 Go, 3,8 Go seront effacés".into() }])));
    shot("02-formatage");
    a.set_kind(2);
    a.set_fs(0);
    a.set_scheme(0);
    a.set_image_name("Windows 11".into());
    a.set_image_detail("Win11_25H2_French_x64.iso, 7,2 Go".into());
    a.set_label("WINDOWS".into());
    shot("03-windows");

    // Vrais clics : chaque zone doit ouvrir le bon panneau, et rien d'autre.
    click(80.0, 155.0);
    assert_eq!(a.get_sheet(), Sheet::Windows);
    shot("04-reglages-windows");
    click(44.0, 90.0);
    assert!(!a.get_local_account(), "case à cocher");
    a.set_local_account(true);
    a.set_sheet(Sheet::None);
    draw();
    click(70.0, 430.0);
    assert_eq!(a.get_sheet(), Sheet::Format);
    shot("05-format");
    a.set_sheet(Sheet::None);
    draw();
    click(90.0, 352.0);
    assert_eq!(a.get_sheet(), Sheet::Keys);
    shot("06-choix-cle");
    click(100.0, 200.0);
    assert_eq!((a.get_sheet(), a.get_drive()), (Sheet::None, 1));
    a.set_drive(0);

    let n = Rc::new(std::cell::Cell::new((0, 0, 0)));
    a.on_launch({ let n = n.clone(); move || n.set((n.get().0 + 1, n.get().1, n.get().2)) });
    a.on_confirmed({ let n = n.clone(); move || n.set((n.get().0, n.get().1 + 1, n.get().2)) });
    a.on_cancel({ let n = n.clone(); move || n.set((n.get().0, n.get().1, n.get().2 + 1)) });
    click(364.0, 270.0);
    assert_eq!(n.get(), (1, 0, 0));
    a.set_confirm_title("Effacer SanDisk Ultra ?".into());
    a.set_confirm_text("Clé de 62 Go, lecteur E:. Ses 41,2 Go de fichiers seront définitivement supprimés.".into());
    a.set_sheet(Sheet::Confirm);
    shot("07-confirmation");
    // Le bouton rond, caché derrière la confirmation, ne doit pas réagir.
    click(364.0, 270.0);
    assert_eq!(n.get(), (1, 0, 0));
    a.set_sheet(Sheet::None);
    draw();
    a.set_phase(Phase::Busy);
    a.set_status("Copie, 134 Mo/s, reste 27 s".into());
    a.set_progress(0.33);
    shot("08-ecriture");
    click(364.0, 270.0);
    assert_eq!(n.get(), (1, 0, 0), "pas de second lancement");
    click(60.0, 430.0);
    assert_eq!(n.get(), (1, 0, 1), "annuler avant la couleur");
    a.set_progress(0.9);
    draw();
    click(60.0, 430.0);
    assert_eq!(n.get(), (1, 0, 2), "annuler sous la couleur, une seule fois");
    a.set_progress(1.0);
    a.set_phase(Phase::Done);
    shot("09-termine");
    click(60.0, 430.0);
    assert_eq!((a.get_phase(), a.get_progress()), (Phase::Idle, 0.0));
    a.set_kind(1);
    a.set_image_name("Ubuntu 26.04".into());
    a.set_image_detail("ubuntu-26.04-desktop-amd64.iso, 6,1 Go".into());
    shot("10-linux");
    a.set_message_title("Ça n’a pas marché".into());
    a.set_message_text("La clé ne répond plus. Rebranchez-la directement sur le PC, puis recommencez.".into());
    a.set_sheet(Sheet::Message);
    shot("11-erreur");
    println!("clics vérifiés");
}
