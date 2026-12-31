# Rufus v2

Une petite appli Windows pour préparer une clé USB : installer Windows, écrire une image Linux ou simplement formater. L'image est en haut, la clé en bas. On appuie sur la flèche, et la couleur descend dans la clé jusqu'à la remplir.

![Avant, pendant et après l'écriture](docs/images/ecriture.png)

> **Version d'essai.** L'appli est testée sur des clés simulées, mais pas encore sur une vraie clé USB. Commencez avec le disque virtuel (voir plus bas) ou une clé dont le contenu ne compte pas.

## Télécharger

Prenez `Rufus-v2.exe` dans les [releases](https://github.com/Julien0ff/rufus-v2/releases). Il n'y a rien à installer.

Il faut Windows 10 ou 11 en 64 bits et un compte administrateur. Le fichier n'est pas signé : Windows peut afficher « Éditeur inconnu ».

## Utiliser

1. Cliquez sur **Choisir une image** et sélectionnez un fichier ISO ou IMG. Sans image, la clé sera seulement formatée.
2. Branchez la clé. Elle apparaît toute seule ; s'il y en a plusieurs, cliquez sur son nom pour changer.
3. Appuyez sur la flèche, puis confirmez. **Tout le contenu de la clé est effacé.**

Les textes soulignés ouvrent les réglages. On peut aussi déposer une image sur l'icône du `.exe`.

![Réglages de Windows, format de la clé et confirmation](docs/images/reglages.png)

## Ce qu'elle sait faire

| | |
|---|---|
| **Installation de Windows** | Compte local, contournement TPM / Secure Boot / RAM, langue et région du PC, refus de la collecte de données, pas de BitLocker automatique |
| **Image Linux** | Copie exacte de l'image |
| **Formatage** | FAT32 (même au-delà de 32 Go), NTFS ou exFAT, en GPT ou MBR, avec choix du cluster et du nom |
| **Contrôles** | Vérification après la copie, recherche de secteurs défectueux et de fausses capacités |

Seules les clés USB et cartes SD amovibles sont proposées, jamais les disques internes ni les disques durs USB. La clé est identifiée de nouveau juste avant l'effacement.

## Limites

- Les clés Windows démarrent en UEFI uniquement, pas sur les anciens PC en BIOS.
- Le compte local est créé sans mot de passe : ajoutez-en un après l'installation.
- Avec « Ignorer TPM », l'installateur peut demander une clé de produit. « Je n'ai pas de clé » permet de continuer.
- En FAT32, un `install.wim` de plus de 4 Go est découpé par DISM. Ces morceaux ne sont pas relus par la vérification, tous les autres fichiers le sont.
- Pas de persistance Linux, de Windows To Go ni de téléchargement d'ISO.

## Essayer sans clé

Placez [`essai-disque-virtuel.ps1`](outils/essai-disque-virtuel.ps1) dans le même dossier que le `.exe`, puis dans PowerShell ouvert en administrateur :

```powershell
powershell -ExecutionPolicy Bypass -File essai-disque-virtuel.ps1
```

Le script crée un disque virtuel de 20 Go, ouvre l'appli, affiche le résultat, puis supprime le disque.

## Développer

L'appli est écrite en Rust, avec [Slint](https://slint.dev) pour l'interface. Le `.exe` se compile depuis Linux avec [zig](https://ziglang.org) et [cargo-zigbuild](https://github.com/rust-cross/cargo-zigbuild).

```sh
cargo test                                               # tests sur des clés simulées
cargo run --example captures -- DOSSIER                  # captures de l'interface et test des clics
cargo zigbuild --release --target x86_64-pc-windows-gnu  # le .exe
```

| Dossier | Contenu |
|---|---|
| `src/run.rs` | Déroulé complet et contrôles avant effacement |
| `src/disk/` | Accès aux disques : Windows, et clés simulées pour les tests |
| `src/fat32.rs`, `src/unattend.rs` | Formatage FAT32, réglages d'installation de Windows |
| `ui/` | Interface |
| `maquette/`, `docs/` | Recherches de style, conception |

## Licence

Le code est sous licence [MIT](LICENSE) : vous pouvez l'utiliser, le modifier et le redistribuer, sans garantie. La police [Gabarito](https://github.com/naipefoundry/gabarito) garde sa licence OFL (`ui/police/OFL.txt`), et Slint est utilisé sous sa licence gratuite.

<a href="https://slint.dev"><img src="https://raw.githubusercontent.com/slint-ui/slint/master/logo/MadeWithSlint-logo-whitebg.png" alt="Fait avec Slint" height="60"></a>

Projet personnel, sans lien avec [Rufus](https://rufus.ie) ni balenaEtcher.
