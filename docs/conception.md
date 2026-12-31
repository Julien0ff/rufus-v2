# Rufus v2 : conception

**But.** Une appli Windows personnelle, en français, qui prépare une clé USB comme Rufus, avec la simplicité d'Etcher. Un seul `.exe` portable.

**Décidé avec l'utilisateur.** Usage personnel. Style E « Le transfert » (voir `maquette/modernes`) : l'image en haut en corail, la clé en bas en vert foncé, un bouton rond entre les deux. Pendant l'écriture, le corail descend dans la clé. Moderne et simple, sans ressembler à Etcher. Les styles essayés avant (premier jet, puis Windows 11 natif) sont abandonnés.

## Ce que fait l'appli
- Clé : liste des clés USB/SD amovibles, rafraîchie toute seule. Disques internes, disque système et disques durs USB jamais proposés.
- Image : ISO/IMG par « Parcourir », en argument, ou en déposant le fichier sur l'icône du `.exe`. Sans image : simple formatage.
- Format : GPT/MBR, FAT32/NTFS/exFAT, cluster, nom, formatage rapide/complet, recherche de secteurs défectueux, vérification.
- ISO Windows (UEFI) : compte local, contournement TPM/Secure Boot/RAM, langue et région du PC, refus de la télémétrie, pas de BitLocker automatique.
- ISO Linux hybride : copie directe, le format vient de l'image.
- Confirmation avec nom, taille et espace occupé avant tout effacement. Annulation possible.

## Règles
- FAT32 par défaut pour Windows ; `install.wim` > 4 Go découpé par DISM en `.swm`. NTFS : petite partition FAT32 de démarrage + partition NTFS (méthode documentée par Microsoft). exFAT refusé pour Windows.
- La clé est réidentifiée (modèle, série, taille) juste avant l'effacement. Refus si l'image est stockée sur la clé.
- Copie directe : le premier bloc est écrit en dernier, pour qu'une copie interrompue ne semble pas valide.

## Hors version 1
Persistance Linux, Windows To Go, téléchargement d'ISO, démarrage BIOS des ISO Windows, glisser-déposer dans la fenêtre (bloqué par Windows pour une appli administrateur).

## Approches
1. **Rust + Slint (retenue)** : interface dessinée sur mesure, un seul fichier, compilable depuis Linux.
2. Rust + Tauri : page web, moins natif, DLL WebView2 à côté du `.exe` en compilation croisée.
3. C# WinUI 3 : le plus natif, mais non compilable ni testable depuis ce poste.
