//! Dessine l'interface dans des images, sans ouvrir de fenêtre : `cargo run --example captures -- DOSSIER`
use slint::{platform::{software_renderer::{MinimalSoftwareWindow, RepaintBufferType}, Platform, WindowAdapter}, ComponentHandle, ModelRc, PhysicalSize, Rgb8Pixel, SharedString, VecModel};
use std::{io::Write, rc::Rc};

slint::include_modules!();

struct P(Rc<MinimalSoftwareWindow>);
impl Platform for P {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> { Ok(self.0.clone()) }
}

fn main() {
    let dir = std::env::args().nth(1).expect("dossier");
    let w = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(P(w.clone()))).unwrap();
    let a = App::new().unwrap();
    a.show().unwrap();
    let shot = |name: &str| {
        slint::platform::update_timers_and_animations();
        // Plusieurs passes : la hauteur n'est connue qu'une fois le contenu créé.
        let mut s = PhysicalSize::new(540, 1);
        let mut px = vec![];
        for _ in 0..3 {
            s.height = a.get_body_height().ceil().max(1.0) as u32;
            w.set_size(s);
            px = vec![Rgb8Pixel::default(); (s.width * s.height) as usize];
            w.request_redraw();
            w.draw_if_needed(|r| { r.render(&mut px, s.width as usize); });
        }
        let mut f = std::fs::File::create(format!("{dir}/{name}.ppm")).unwrap();
        write!(f, "P6 {} {} 255\n", s.width, s.height).unwrap();
        f.write_all(&px.iter().flat_map(|p| [p.r, p.g, p.b]).collect::<Vec<_>>()).unwrap();
    };
    a.set_status("Prêt".into());
    a.set_fs(2);
    a.set_scheme(1);
    a.set_label("CLE USB".into());
    a.set_user("Utilisateur".into());
    shot("1-sans-cle");
    a.set_drives(ModelRc::new(VecModel::from(vec![SharedString::from("SanDisk Ultra (E:), 64 Go")])));
    a.set_drive(0);
    shot("2-formatage");
    a.set_kind(2);
    a.set_fs(0);
    a.set_scheme(0);
    a.set_image_name("Win11_25H2_French_x64.iso".into());
    a.set_image_detail("Windows, 7,2 Go".into());
    a.set_label("WINDOWS".into());
    shot("3-windows");
    a.set_win_open(true);
    a.set_opt_open(true);
    shot("4-reglages");
    a.set_theme(slint::language::ColorScheme::Dark);
    shot("4b-sombre");
    a.set_win_open(false);
    a.set_opt_open(false);
    a.set_confirm_title("Effacer SanDisk Ultra (E:), 64 Go ?".into());
    a.set_confirm_text("41,2 Go de données seront définitivement supprimées.".into());
    a.set_confirming(true);
    shot("5-confirmation");
    a.set_confirming(false);
    a.set_busy(true);
    a.set_progress(0.51);
    a.set_status("Copie, 51 %, 134 Mo/s, reste 27 s".into());
    shot("6-ecriture");
    a.set_theme(slint::language::ColorScheme::Light);
    a.set_busy(false);
    a.set_status("Prêt".into());
    a.set_notice(1);
    a.set_notice_text("La clé est prête, vous pouvez la retirer. Pour démarrer dessus, ouvrez le menu de démarrage du PC (souvent F12, F11, F8 ou Échap).".into());
    shot("7-termine");
    a.set_kind(1);
    a.set_image_name("ubuntu-26.04-desktop-amd64.iso".into());
    a.set_image_detail("Copie directe, 6,1 Go".into());
    a.set_notice(2);
    a.set_notice_text("La clé ne répond plus. Rebranchez-la directement sur le PC, puis recommencez.".into());
    shot("8-linux-erreur");
}
