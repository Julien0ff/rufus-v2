//! Vérifie que la vraie fenêtre suit la hauteur de son contenu.
slint::include_modules!();
use slint::ComponentHandle;
fn main() {
    let a = App::new().unwrap();
    a.set_kind(2);
    let (w, mut n) = (a.as_weak(), 0);
    let t = slint::Timer::default();
    t.start(slint::TimerMode::Repeated, std::time::Duration::from_millis(400), move || {
        let a = w.unwrap();
        println!("contenu {} fenêtre {:?}", a.get_body_height(), a.window().size().to_logical(a.window().scale_factor()));
        n += 1;
        a.set_win_open(n % 2 == 1);
        if n == 5 { slint::quit_event_loop().unwrap() }
    });
    a.run().unwrap();
}
