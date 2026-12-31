# Rufus v2

Prépare une clé USB : simple formatage, installation de Windows, ou image Linux.

## Utiliser
Copiez `Rufus v2.exe` sur un PC Windows 10 ou 11 et lancez-le (il demande les droits administrateur). Windows peut afficher « Éditeur inconnu » : le fichier n'est pas signé.

Choisir l'image : bouton « Parcourir », ou déposer le fichier ISO sur l'icône du `.exe`.

## Essayer sans risquer une vraie clé
Dans PowerShell ouvert en administrateur, avec le script et le `.exe` dans le même dossier :

    powershell -ExecutionPolicy Bypass -File essai-disque-virtuel.ps1

## À savoir
- Seules les clés USB et cartes SD amovibles sont proposées. Les disques durs et SSD USB ne le sont pas.
- ISO Windows : démarrage UEFI uniquement. Le compte local est créé sans mot de passe, à définir après l'installation.
- Avec « Ignorer TPM », l'installateur demande une clé de produit : « Je n'ai pas de clé » permet de continuer.
- En FAT32, un `install.wim` de plus de 4 Go est découpé par DISM. Ces morceaux ne sont pas relus par la vérification ; tous les autres fichiers le sont.

## Développer (depuis Linux)
    cargo test                                                    # cœur, clés simulées
    cargo run --example captures -- DOSSIER                       # images de l'interface
    cargo zigbuild --release --target x86_64-pc-windows-gnu       # .exe (zig et cargo-zigbuild requis)

Conception : `docs/conception.md`. Maquettes : `maquette/`.
