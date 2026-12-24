// Contenu de la documentation interactive. À mettre à jour avec le code qu'il décrit.
"use strict";

const G = 1024 ** 3, M = 1024 ** 2;

const DISK = {
  name: "/", children: [
    { name: "home", children: [
      { name: "Projets", children: [
        { name: "moteur/target", size: 14.2 * G, owner: "cargo" },
        { name: "site/node_modules", size: 2.6 * G, owner: "npm" },
        { name: "moteur/src", size: 420 * M, owner: "moteur" },
      ] },
      { name: ".cache", children: [
        { name: "yay", size: 6.1 * G, owner: "yay" },
        { name: "mozilla", size: 1.9 * G, owner: "firefox" },
        { name: "pip", size: 1.1 * G, owner: "python" },
      ] },
      { name: ".local/share", children: [
        { name: "Steam", size: 38 * G, owner: "steam" },
        { name: "Trash", size: 3.4 * G, owner: "corbeille" },
      ] },
      { name: "Images", size: 9.7 * G, owner: "sans propriétaire" },
    ] },
    { name: "var", children: [
      { name: "cache/pacman/pkg", size: 11.8 * G, owner: "pacman" },
      { name: "lib/docker", size: 17.5 * G, owner: "docker" },
      { name: "log/journal", size: 2.2 * G, owner: "systemd" },
    ] },
    { name: "usr", children: [
      { name: "lib", size: 7.6 * G, owner: "paquets" },
      { name: "share", size: 3.9 * G, owner: "paquets" },
      { name: "bin", size: 1.2 * G, owner: "paquets" },
    ] },
    { name: "boot", size: 310 * M, owner: "linux" },
  ],
};

const LAYERS = [
  { name: "Paquets", how: "base locale de pacman", trust: "Certaine" },
  { name: "Sources connues", how: "détecteurs : cargo, Docker, journald…", trust: "Certaine" },
  { name: "Marqueurs de projet", how: "Cargo.toml, package.json, .git…", trust: "Forte" },
  { name: "Chemins XDG", how: "~/.cache, ~/.config, ~/.local/share", trust: "Moyenne" },
  { name: "Observation", how: "programme vu par fanotify à l’écriture", trust: "Observée" },
];

const OWNED_PATHS = [
  { path: "/usr/bin/git", layer: 0, owner: "git", why: "le paquet git déclare ce fichier" },
  { path: "/var/lib/docker/overlay2", layer: 1, owner: "Docker", why: "un détecteur mesure les données de Docker" },
  { path: "~/Projets/moteur/src", layer: 2, owner: "moteur", why: "le dossier contient un Cargo.toml" },
  { path: "~/.config/mpv", layer: 3, owner: "mpv", why: "le nom du dossier correspond à une application installée" },
  { path: "/srv/export.tar", layer: 4, owner: "rsync", why: "fanotify a vu rsync écrire ce fichier" },
  { path: "/srv/ancien.img", layer: null, owner: null, why: "aucune couche ne le reconnaît : il reste orphelin et visible" },
];

const STEPS = ["Demande", "Garde", "Simulation", "Confirmation", "Exécution", "Journal"];

const CLEANUPS = [
  { name: "Cache pacman", steps: [
    { text: "L’action fait partie d’un catalogue fermé. Aucune commande libre n’est acceptée.", term: "<cmd>$ hdg-disk clean paccache_keep2 --execute</cmd>" },
    { text: "Cette action ne reçoit aucun chemin : la garde vérifie seulement qu’elle est autorisée dans le helper.", term: "action   paccache_keep2\nchemin   aucun\n<ok>autorisée dans hdg-disk-helper</ok>" },
    { text: "Le gain vient de la liste de fichiers donnée par paccache, sans estimation forfaitaire.", term: "commande  paccache -rk2\ngain      5.8 Gio, mesuré sur 214 fichiers" },
    { text: "La commande exacte est affichée. Sans réponse positive, rien n’est lancé.", term: "Exécuter cette commande ? [o/N] <cmd>o</cmd>" },
    { text: "Le helper demande une autorisation à Polkit, puis lance la commande. Le cache est mesuré avant et après.", term: "Polkit    <ok>autorisé</ok>\npaccache  <ok>terminé</ok>\nlibéré    5.8 Gio" },
    { text: "Succès comme échec sont inscrits dans le journal.", term: "/var/lib/hdg-disk/actions.log\n{\"action_id\":\"paccache_keep2\",\"success\":true,…}" },
  ] },
  { name: "Mise à la corbeille", steps: [
    { text: "Plusieurs dossiers peuvent être marqués dans l’Arborescence et traités en une fois.", term: "<cmd>$ hdg-disk clean move_to_trash --path ~/.cache/exemple --execute</cmd>" },
    { text: "Le chemin est comparé aux zones protégées dans les deux sens : dedans, ou les contenant.", term: "~/.cache/exemple\n<ok>hors des zones protégées</ok>\n<ok>aucun programme ouvert ne l’utilise</ok>" },
    { text: "Un déplacement ne libère rien tant que la corbeille n’est pas vidée. Le résultat le dit.", term: "vers         ~/.local/share/Trash\nrécupérable  740 Mio au vidage" },
    { text: "Le chemin réel est affiché une dernière fois.", term: "Exécuter cette action ? [o/N] <cmd>o</cmd>" },
    { text: "Le nom est réservé, puis le dossier déplacé. Un échec laisse la source intacte.", term: "<ok>déplacé dans la corbeille</ok>\nlibéré  0 o" },
    { text: "L’action reste traçable, et le dossier restaurable depuis n’importe quel gestionnaire de fichiers.", term: "~/.local/state/hdg-disk/actions.log\n{\"action_id\":\"move_to_trash\",\"success\":true,…}" },
  ] },
  { name: "Chemin protégé", steps: [
    { text: "Une faute de frappe ou un mauvais clic peut viser un dossier sensible.", term: "<cmd>$ hdg-disk clean move_to_trash --path ~/.ssh --execute</cmd>" },
    { text: "Les secrets, le système, les fichiers de paquets et les dossiers des autres utilisateurs sont refusés. Le parcours s’arrête ici.", term: "~/.ssh\n<ko>refusé : chemin protégé par hdg-disk</ko>\ncode de sortie 1" },
  ] },
];

// x, y, largeur ; la hauteur est constante.
const NODES = {
  cli: { x: 60, y: 46, w: 190, label: "hdg-disk", sub: "ligne de commande", right: "Utilisateur", text: "Toutes les fonctions en terminal, avec une sortie JSON pour les scripts.", src: "hdg-disk-cli" },
  gui: { x: 470, y: 46, w: 190, label: "hdg-disk-gui", sub: "interface egui", right: "Utilisateur", text: "Les vues, la treemap et la confirmation des nettoyages. Aucune consommation de CPU au repos.", src: "hdg-disk-gui" },
  core: { x: 34, y: 186, w: 155, label: "core", sub: "scanner et arbre", right: "Utilisateur", text: "Parcourt le disque en parallèle avec statx et range le résultat dans un arbre compact.", src: "hdg-disk-core" },
  sources: { x: 200, y: 186, w: 155, label: "sources", sub: "attribution, nettoyage", right: "Utilisateur", text: "Lit la base pacman, lance les détecteurs, attribue les octets et prépare les nettoyages.", src: "hdg-disk-sources" },
  index: { x: 366, y: 186, w: 155, label: "index", sub: "instantanés, historique", right: "Utilisateur", text: "Garde le dernier scan en zstd et l’historique dans redb, avec une rétention bornée.", src: "hdg-disk-index" },
  volumes: { x: 532, y: 186, w: 155, label: "volumes", sub: "montage, santé", right: "Utilisateur", text: "Suit les disques en temps réel, demande les montages, déverrouillages et éjections, et lit la santé SMART.", src: "hdg-disk-volumes" },
  fanotify: { x: 34, y: 368, w: 155, label: "fanotify", sub: "observation, en option", right: "Root, désactivé par défaut", text: "Note quel programme crée quel fichier. Chaque utilisateur ne voit que les siens.", src: "hdg-disk-helper" },
  helper: { x: 200, y: 368, w: 155, label: "hdg-disk-helper", sub: "service D-Bus", right: "Root, liste fermée d’actions", text: "Seul programme privilégié du projet. Il refuse tout chemin et toute commande libre.", src: "hdg-disk-helper" },
  polkit: { x: 366, y: 368, w: 155, label: "Polkit", sub: "autorisation", right: "Service du système", text: "Décide si l’utilisateur peut lancer une action privilégiée, au besoin avec un mot de passe.", src: "paquet polkit" },
  udisks: { x: 532, y: 368, w: 155, label: "UDisks2", sub: "disques du système", right: "Root, service du système", text: "Monte, déverrouille et éjecte les volumes pour tous les bureaux Linux. hdg-disk n’ajoute donc aucun privilège.", src: "paquet udisks2" },
};

const LINKS = [
  ["cli", "core"], ["cli", "sources"], ["cli", "index"], ["cli", "volumes"],
  ["gui", "core"], ["gui", "sources"], ["gui", "index"], ["gui", "volumes"],
  ["cli", "helper"], ["gui", "helper"], ["fanotify", "helper"], ["helper", "polkit"], ["polkit", "udisks"], ["volumes", "udisks"],
];

const COMMANDS = [
  ["hdg-disk scan ~ --top 10", "Classer les plus gros dossiers"],
  ["hdg-disk scan / --save", "Enregistrer un scan pour suivre la croissance"],
  ["hdg-disk scan ~ --json --exclude ~/.cache", "Exporter en JSON sans un dossier"],
  ["hdg-disk scan /usr --json-ncdu", "Exporter au format ncdu"],
  ["hdg-disk sources /", "Voir les caches et données connus d’Arch"],
  ["hdg-disk programs / --cached", "Espace par programme, sans rescanner"],
  ["hdg-disk growth /", "Voir ce qui a grossi depuis le scan précédent"],
  ["hdg-disk open-deleted", "Fichiers supprimés mais encore ouverts"],
  ["hdg-disk live --interval 2", "Suivre les écritures en direct"],
  ["hdg-disk volumes", "Lister les disques et leurs volumes"],
  ["hdg-disk mount PHOTOS", "Monter un volume par son nom"],
  ["hdg-disk unlock /dev/sdb2", "Déverrouiller un volume chiffré et le monter"],
  ["hdg-disk eject /dev/sdb", "Retirer un disque USB sans risque"],
  ["hdg-disk health --refresh", "Relire la santé SMART des disques"],
  ["hdg-disk clean --list", "Lister les nettoyages possibles"],
  ["hdg-disk clean journal_vacuum", "Simuler le nettoyage du journal systemd"],
  ["hdg-disk clean paccache_keep2 --keep 3 --execute", "Nettoyer le cache pacman en gardant 3 versions"],
  ["hdg-disk clean move_to_trash --path ~/.cache/exemple --execute", "Mettre un dossier à la corbeille"],
];
