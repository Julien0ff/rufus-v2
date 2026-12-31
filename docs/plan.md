# Rufus v2 : plan

**Goal:** `.exe` Windows portable qui formate et rend bootable une clé USB.
**Architecture:** cœur testable sans Windows (`image`, `fat32`, `unattend`, `io`, `run`) derrière le trait `disk::Platform` ; `disk/windows.rs` parle à Win32, `disk/demo.rs` simule. L'interface Slint ne fait qu'émettre un `Job` et afficher des `Event`.
**Tech Stack:** Rust 2021, Slint 1.x (rendu logiciel), windows-sys, cargo-zigbuild.
**Spec:** `docs/conception.md`

## Review Focus
1. Clé remplacée entre le choix et le lancement : refus. (`run`)
2. Image plus grande que la clé : refus avant effacement. (`run`)
3. Clé retirée ou annulation en cours : arrêt net, message clair. (`io`, `run`)
4. Nom d'utilisateur ou de clé avec caractères interdits ou XML : refusé/échappé. (`unattend`, `run`)
5. Image non bootable ou fichier quelconque : refus à la sélection. (`image`)

## Tâches
- [x] 1. Socle : Cargo, build.rs (manifeste administrateur), `.exe` Slint compilé depuis Linux
- [x] 2. `fat32::format`, relu par la crate `fatfs` (tailles 1 à 128 Go)
- [x] 3. `image::sniff`, `unattend::xml`
- [x] 4. `io` : copie directe, vérification, effacement, secteurs, copie de fichiers
- [x] 5. `run::run` + plateforme simulée, de bout en bout pour les trois modes
- [x] 6. `disk/windows.rs`
- [x] 7. Interface « Le transfert », captures et clics vérifiés par `examples/captures.rs`
- [ ] 8. `.exe` final et tests Wine faits ; reste l’essai sur un vrai Windows (disque virtuel, puis clé)
