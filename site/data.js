// Contenu de la documentation interactive macOS. À mettre à jour avec le code qu'il décrit.
"use strict";

const G = 1024 ** 3, M = 1024 ** 2;

const DISK = {
  name: "/", children: [
    { name: "Users/alice", children: [
      { name: "Developer", children: [
        { name: "moteur/target", size: 14.2 * G, owner: "cargo" },
        { name: "app/node_modules", size: 2.6 * G, owner: "npm" },
        { name: "ios/.build", size: 1.8 * G, owner: "swift" },
      ] },
      { name: "Library", children: [
        { name: "Developer/Xcode/DerivedData", size: 18.4 * G, owner: "Xcode" },
        { name: "Caches/Homebrew", size: 4.1 * G, owner: "Homebrew" },
        { name: "Caches/Google/Chrome", size: 2.2 * G, owner: "Google Chrome" },
        { name: "Application Support/MobileSync/Backup", size: 24.0 * G, owner: "Finder / MobileSync" },
      ] },
      { name: ".Trash", size: 3.4 * G, owner: "Corbeille" },
    ] },
    { name: "Applications", children: [
      { name: "Xcode.app", size: 12.6 * G, owner: "Xcode" },
      { name: "Docker.app", size: 2.4 * G, owner: "Docker" },
    ] },
    { name: "opt/homebrew", children: [
      { name: "Cellar", size: 3.8 * G, owner: "Homebrew" },
      { name: "Caskroom", size: 1.2 * G, owner: "Homebrew" },
    ] },
    { name: "System", size: 11.4 * G, owner: "macOS" },
  ],
};

const LAYERS = [
  { name: "Apps & Paquets", how: "bundles .app, Homebrew Cellar/Caskroom et reçus Apple", trust: "Certaine" },
  { name: "Sources connues", how: "détecteurs macOS : Xcode, Homebrew, Time Machine, Docker…", trust: "Certaine" },
  { name: "Marqueurs de projet", how: "Cargo.toml, Package.swift, .xcodeproj, package.json…", trust: "Forte" },
  { name: "Bibliothèque macOS", how: "~/Library/*, /Library/* et ~/.cache/*", trust: "Moyenne" },
];

const OWNED_PATHS = [
  { path: "/Applications/Xcode.app", layer: 0, owner: "Xcode", why: "le bundle .app déclare CFBundleIdentifier com.apple.dt.Xcode" },
  { path: "~/Library/Developer/Xcode/DerivedData", layer: 1, owner: "Xcode", why: "un détecteur mesure les artefacts Xcode" },
  { path: "~/Developer/moteur/Package.swift", layer: 2, owner: "moteur", why: "le dossier contient un Package.swift" },
  { path: "~/Library/Containers/com.apple.Safari", layer: 3, owner: "Safari", why: "le bundle ID correspond à Safari" },
  { path: "~/Divers/archive.dmg", layer: null, owner: null, why: "aucune couche ne le reconnaît : il reste orphelin et visible" },
];

const STEPS = ["Demande", "Garde", "Simulation", "Confirmation", "Exécution", "Journal"];

const CLEANUPS = [
  { name: "Snapshots Time Machine", steps: [
    { text: "L’action fait partie d’un catalogue fermé. Aucune commande libre n’est acceptée.", term: "<cmd>$ adg-disk clean tm_thin_snapshots --execute</cmd>" },
    { text: "Cette action ne reçoit aucun chemin : seule l’action whitelistée peut demander une élévation.", term: "action   tm_thin_snapshots\nchemin   aucun\n<ok>autorisée avec élévation ponctuelle</ok>" },
    { text: "La commande exacte est affichée avant toute confirmation.", term: "commande  tmutil thinlocalsnapshots / 10000000000 4\nadmin     oui" },
    { text: "Sans réponse positive, rien n’est lancé.", term: "Confirmer l'exécution ? [o/N] <cmd>o</cmd>" },
    { text: "sudo (CLI) ou osascript (GUI) demande le mot de passe ou Touch ID une seule fois.", term: "sudo / osascript  <ok>autorisé</ok>\ntmutil            <ok>terminé</ok>" },
    { text: "Succès comme échec sont inscrits dans le journal local.", term: "~/Library/Logs/adg-disk/actions.log\n{\"action_id\":\"tm_thin_snapshots\",\"success\":true,…}" },
  ] },
  { name: "Mise à la Corbeille", steps: [
    { text: "Plusieurs dossiers peuvent être marqués dans l’Arborescence et traités en une fois.", term: "<cmd>$ adg-disk clean move_to_trash --path ~/Library/Caches/exemple --execute</cmd>" },
    { text: "Le chemin est vérifié face aux zones protégées macOS et aux applications ouvertes.", term: "~/Library/Caches/exemple\n<ok>hors des zones protégées</ok>\n<ok>aucune app ouverte ne l’utilise</ok>" },
    { text: "Le déplacement vers ~/.Trash est réversible tant que la Corbeille n’est pas vidée.", term: "vers         ~/.Trash\nrécupérable  740 Mio au vidage" },
    { text: "Le chemin réel est affiché une dernière fois.", term: "Confirmer l'exécution ? [o/N] <cmd>o</cmd>" },
    { text: "En cas de collision, le nom est suffixé (nom 2, nom 3…).", term: "<ok>déplacé dans ~/.Trash</ok>\nlibéré  0 o" },
    { text: "L’action reste traçable et restaurable depuis le Finder.", term: "~/Library/Logs/adg-disk/actions.log\n{\"action_id\":\"move_to_trash\",\"success\":true,…}" },
  ] },
  { name: "Chemin protégé", steps: [
    { text: "Une faute de frappe ou un mauvais clic peut viser un dossier sensible.", term: "<cmd>$ adg-disk clean move_to_trash --path ~/Library/Keychains --execute</cmd>" },
    { text: "Les secrets, /System, /Applications, /opt/homebrew et ~/Library entier sont refusés.", term: "~/Library/Keychains\n<ko>refusé : chemin protégé par adg-disk</ko>\ncode de sortie 1" },
  ] },
];

const NODES = {
  cli: { x: 60, y: 46, w: 190, label: "adg-disk", sub: "ligne de commande", right: "Utilisateur", text: "Toutes les fonctions en terminal, avec sortie JSON pour les scripts.", src: "adg-disk-cli" },
  gui: { x: 470, y: 46, w: 190, label: "adg-disk-gui", sub: "interface egui", right: "Utilisateur", text: "Vues, treemap et confirmation des nettoyages dans adg-disk.app.", src: "adg-disk-gui" },
  core: { x: 34, y: 186, w: 155, label: "core", sub: "scanner POSIX/APFS", right: "Utilisateur", text: "Parcourt le disque en parallèle (fstatat), gère les firmlinks APFS et lsof +L1.", src: "adg-disk-core" },
  sources: { x: 200, y: 186, w: 155, label: "sources", sub: "attribution, nettoyage", right: "Utilisateur", text: "Registre .app/Homebrew, détecteurs macOS, libproc I/O et nettoyage sûr.", src: "adg-disk-sources" },
  index: { x: 366, y: 186, w: 155, label: "index", sub: "instantanés, historique", right: "Utilisateur", text: "Garde le dernier scan en zstd (ADGD) et l’historique dans redb.", src: "adg-disk-index" },
  volumes: { x: 532, y: 186, w: 155, label: "volumes", sub: "diskutil, SMART", right: "Utilisateur", text: "Lit les plists de diskutil, la santé smartctl et les processus lsof.", src: "adg-disk-volumes" },
  elevation: { x: 200, y: 368, w: 155, label: "sudo / osascript", sub: "élévation ponctuelle", right: "À la demande", text: "Utilisé uniquement pour tmutil thinlocalsnapshots, sans démon permanent.", src: "cleanup/elevation.rs" },
  diskutil: { x: 532, y: 368, w: 155, label: "diskutil / smartctl", sub: "outils macOS", right: "Système", text: "Monte, démonte, déverrouille APFS chiffré, éjecte et lit l’état SMART.", src: "macOS / Homebrew" },
};

const LINKS = [
  ["cli", "core"], ["cli", "sources"], ["cli", "index"], ["cli", "volumes"],
  ["gui", "core"], ["gui", "sources"], ["gui", "index"], ["gui", "volumes"],
  ["sources", "elevation"], ["volumes", "diskutil"],
];

const COMMANDS = [
  ["adg-disk scan ~ --top 10", "Classer les plus gros dossiers"],
  ["adg-disk scan / --save", "Enregistrer un scan pour suivre la croissance"],
  ["adg-disk scan ~ --json --exclude ~/Library/Caches", "Exporter en JSON sans un dossier"],
  ["adg-disk scan /Applications --json-ncdu", "Exporter au format ncdu"],
  ["adg-disk sources /", "Voir les caches et données macOS détectés"],
  ["adg-disk programs ~ --cached", "Espace par application, sans rescanner"],
  ["adg-disk growth /", "Voir ce qui a grossi depuis le scan précédent"],
  ["adg-disk open-deleted", "Fichiers supprimés encore ouverts (lsof +L1)"],
  ["adg-disk live --interval 2", "Suivre les écritures en direct (libproc)"],
  ["adg-disk refresh-app-index", "Rafraîchir l’index .app et Homebrew"],
  ["adg-disk volumes", "Lister les disques et volumes APFS"],
  ["adg-disk mount PHOTOS", "Monter un volume par son nom"],
  ["adg-disk unlock ARCHIVES", "Déverrouiller un volume APFS chiffré"],
  ["adg-disk eject disk4", "Éjecter un disque USB / Thunderbolt"],
  ["adg-disk health --refresh", "Relire la santé SMART via smartctl"],
  ["adg-disk clean --list", "Lister les nettoyages autorisés"],
  ["adg-disk clean xcode_derived_data_clean --execute", "Vider Xcode DerivedData"],
  ["adg-disk clean brew_cleanup --execute", "Nettoyer le cache Homebrew"],
  ["adg-disk clean tm_thin_snapshots --execute", "Purger les snapshots Time Machine (admin)"],
  ["adg-disk clean move_to_trash --path ~/Library/Caches/exemple --execute", "Mettre un dossier à la Corbeille"],
];
