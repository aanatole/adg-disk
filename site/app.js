"use strict";

const $ = (id) => document.getElementById(id);
const SVG = "http://www.w3.org/2000/svg";
const TINTS = ["#4a6980", "#926248", "#46765e", "#6c5c92", "#8c703e", "#3a7476", "#8e5268", "#647646", "#4c629e", "#6e767e"];

function el(tag, props = {}, ...children) {
  const node = Object.assign(document.createElement(tag), props);
  node.append(...children);
  return node;
}

function press(group, active) {
  for (const button of group) button.setAttribute("aria-pressed", String(button === active));
}

function copyButton(text) {
  const button = el("button", { type: "button", textContent: "Copier" });
  button.addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(text);
      button.textContent = "Copié";
    } catch {
      button.textContent = "Copie refusée";
    }
    setTimeout(() => { button.textContent = "Copier"; }, 1500);
  });
  return button;
}

function formatBytes(bytes) {
  const units = ["o", "Kio", "Mio", "Gio", "Tio"];
  let unit = 0;
  while (bytes >= 1024 && unit < units.length - 1) { bytes /= 1024; unit += 1; }
  return `${bytes.toFixed(bytes < 10 ? 2 : bytes < 100 ? 1 : 0)} ${units[unit]}`;
}

// --- Treemap ---

const sizeOf = (node) => node.size ?? node.children.reduce((sum, child) => sum + sizeOf(child), 0);

/** Découpe squarified : remplit le petit côté tant que les tuiles se rapprochent du carré. */
function squarify(items, x, y, w, h) {
  const total = items.reduce((sum, item) => sum + item.value, 0);
  const scale = (w * h) / total;
  const queue = items.map((item) => ({ ...item, area: item.value * scale })).sort((a, b) => b.area - a.area);
  const placed = [];
  const worst = (row, side) => {
    const sum = row.reduce((s, r) => s + r.area, 0);
    return Math.max(...row.map((r) => Math.max((side * side * r.area) / (sum * sum), (sum * sum) / (side * side * r.area))));
  };
  while (queue.length) {
    const side = Math.min(w, h);
    const row = [queue.shift()];
    while (queue.length && worst([...row, queue[0]], side) <= worst(row, side)) row.push(queue.shift());
    const thickness = row.reduce((s, r) => s + r.area, 0) / side;
    let offset = 0;
    for (const r of row) {
      const length = r.area / thickness;
      placed.push(w >= h
        ? { ...r, x, y: y + offset, w: thickness, h: length }
        : { ...r, x: x + offset, y, w: length, h: thickness });
      offset += length;
    }
    if (w >= h) { x += thickness; w -= thickness; } else { y += thickness; h -= thickness; }
  }
  return placed;
}

function initTreemap() {
  const box = $("tm"), status = $("tm-status"), crumbs = $("tm-crumbs");
  const modes = [...document.querySelectorAll("[data-tm-color]")];
  let path = [DISK], mode = "folder";

  const owners = [];
  (function collect(node) {
    if (node.owner && !owners.includes(node.owner)) owners.push(node.owner);
    node.children?.forEach(collect);
  })(DISK);

  const mainOwner = (node) => {
    if (node.owner) return node.owner;
    const totals = new Map();
    (function add(n) {
      if (n.owner) totals.set(n.owner, (totals.get(n.owner) ?? 0) + n.size);
      n.children?.forEach(add);
    })(node);
    return [...totals].sort((a, b) => b[1] - a[1])[0][0];
  };

  function open(nodes, focus = false) {
    path = nodes;
    draw();
    if (focus) box.querySelector("button")?.focus();
  }

  function draw() {
    const current = path.at(-1), total = sizeOf(current);
    crumbs.replaceChildren(...path.map((node, i) => {
      const button = el("button", { type: "button", textContent: node.name, disabled: i === path.length - 1 });
      button.addEventListener("click", () => open(path.slice(0, i + 1), true));
      return button;
    }));
    const items = current.children.map((node, i) => ({ node, value: sizeOf(node), index: i }));
    box.replaceChildren(...squarify(items, 0, 0, box.clientWidth, box.clientHeight).map((tile) => {
      const { node, value } = tile;
      const owner = mainOwner(node);
      const share = `${((value / total) * 100).toFixed(1)} %`;
      const label = `${node.name}, ${formatBytes(value)}, ${share}, ${node.owner ? "programme" : "surtout"} : ${owner}`;
      const button = el("button", { type: "button", className: "tile", title: label });
      button.setAttribute("aria-label", label);
      if (tile.w > 58 && tile.h > 26) button.append(el("span", { textContent: node.name }));
      if (tile.w > 58 && tile.h > 46) button.append(el("span", { textContent: mode === "owner" ? owner : formatBytes(value) }));
      const tint = mode === "owner" ? owners.indexOf(owner) : tile.index + path.length * 3;
      Object.assign(button.style, {
        left: `${tile.x}px`, top: `${tile.y}px`, width: `${tile.w}px`, height: `${tile.h}px`,
        background: TINTS[tint % TINTS.length],
      });
      if (!node.children) button.dataset.leaf = "";
      const say = () => { status.textContent = label; };
      button.addEventListener("pointerenter", say);
      button.addEventListener("focus", say);
      button.addEventListener("click", () => (node.children ? open([...path, node], true) : say()));
      return button;
    }));
    status.textContent = `${current.name} : ${formatBytes(total)} alloués, ${current.children.length} entrées`;
  }

  for (const button of modes) {
    button.addEventListener("click", () => { mode = button.dataset.tmColor; press(modes, button); draw(); });
  }
  new ResizeObserver(draw).observe(box);
}

// --- Attribution ---

function initAttribution() {
  const chips = OWNED_PATHS.map((entry) => {
    const button = el("button", { type: "button", textContent: entry.path });
    button.addEventListener("click", () => select(entry, button));
    return button;
  });
  $("at-paths").append(...chips);

  function select(entry, chip) {
    press(chips, chip);
    $("at-layers").replaceChildren(...LAYERS.map((layer, i) => {
      const hit = i === entry.layer;
      const tested = entry.layer === null || i <= entry.layer;
      return el("li", { className: hit ? "hit" : "miss" },
        el("b", { textContent: i + 1 }),
        el("strong", { textContent: layer.name }),
        el("small", { textContent: hit ? entry.why : layer.how }),
        el("em", { textContent: hit ? `Confiance : ${layer.trust.toLowerCase()}` : tested ? "Non reconnu" : "Non consultée" }));
    }));
    $("at-status").textContent = entry.owner
      ? `${entry.path} appartient à ${entry.owner}.`
      : `${entry.path} : ${entry.why}.`;
  }
  select(OWNED_PATHS[0], chips[0]);
}

// --- Nettoyage ---

/** Affiche le texte d'un terminal ; seules les balises cmd, ok et ko sont interprétées. */
function renderTerminal(text) {
  return text.split(/(<(?:cmd|ok|ko)>.*?<\/(?:cmd|ok|ko)>)/s).map((part) => {
    const match = part.match(/^<(cmd|ok|ko)>(.*)<\/\1>$/s);
    return match ? el("span", { className: match[1], textContent: match[2] }) : part;
  });
}

function initCleanup() {
  let current = CLEANUPS[0], step = 0;
  const chips = CLEANUPS.map((item) => {
    const button = el("button", { type: "button", textContent: item.name });
    button.addEventListener("click", () => { current = item; step = 0; press(chips, button); draw(); });
    return button;
  });
  $("cl-cases").append(...chips);
  press(chips, chips[0]);

  const steps = STEPS.map((name, i) => {
    const button = el("button", { type: "button", textContent: name });
    button.addEventListener("click", () => { step = i; draw(); });
    return button;
  });
  $("cl-steps").append(...steps.map((button) => el("li", {}, button)));
  $("cl-prev").addEventListener("click", () => { step -= 1; draw(); });
  $("cl-next").addEventListener("click", () => { step += 1; draw(); });

  function draw() {
    press(steps, steps[step]);
    steps.forEach((button, i) => { button.disabled = i >= current.steps.length; });
    $("cl-title").textContent = STEPS[step];
    $("cl-text").textContent = current.steps[step].text;
    $("cl-term").replaceChildren(...renderTerminal(current.steps[step].term));
    $("cl-prev").disabled = step === 0;
    $("cl-next").disabled = step === current.steps.length - 1;
  }
  draw();
}

// --- Architecture ---

function initArchitecture() {
  const svg = $("ar"), H = 58;
  const make = (tag, attrs, text) => {
    const node = document.createElementNS(SVG, tag);
    for (const [key, value] of Object.entries(attrs)) node.setAttribute(key, value);
    if (text) node.textContent = text;
    return node;
  };

  svg.append(
    make("rect", { class: "zone-box", x: 10, y: 10, width: 700, height: 262, rx: 16 }),
    make("text", { class: "zone", x: 26, y: 32 }, "Sans privilège"),
    make("rect", { class: "zone-box root", x: 10, y: 326, width: 700, height: 130, rx: 16 }),
    make("text", { class: "zone", x: 26, y: 348 }, "Avec privilèges"),
  );

  const paths = LINKS.map(([from, to]) => {
    const a = NODES[from], b = NODES[to];
    let d;
    if (a.y === b.y) {
      const y = a.y + H / 2;
      // Un lien qui saute un voisin passe dessous.
      const next = !Object.values(NODES).some((n) => n.y === a.y && n.x > a.x && n.x < b.x);
      d = next ? `M${a.x + a.w} ${y}H${b.x}` : `M${a.x + a.w / 2} ${a.y + H}v14H${b.x + b.w / 2}v-14`;
    } else {
      const x1 = a.x + a.w / 2, x2 = b.x + b.w / 2, y1 = a.y + H, y2 = b.y, mid = (y1 + y2) / 2;
      const side = b.y - a.y > 200;
      const edge = a.x < 360 ? 26 : 696;
      d = side
        ? `M${a.x < 360 ? a.x : a.x + a.w} ${a.y + H / 2}H${edge}V${b.y - 58}H${x2}V${y2}`
        : `M${x1} ${y1}C${x1} ${mid} ${x2} ${mid} ${x2} ${y2}`;
    }
    const path = make("path", { d });
    svg.append(path);
    return path;
  });

  const groups = {};
  for (const [id, node] of Object.entries(NODES)) {
    const group = make("g", { class: "node", tabindex: 0, role: "button", "aria-label": `${node.label}, ${node.sub}` });
    group.append(
      make("rect", { x: node.x, y: node.y, width: node.w, height: H, rx: 12 }),
      make("text", { x: node.x + node.w / 2, y: node.y + 25 }, node.label),
      make("text", { class: "sub", x: node.x + node.w / 2, y: node.y + 43 }, node.sub),
    );
    group.addEventListener("click", () => select(id));
    group.addEventListener("keydown", (event) => {
      if (event.key === "Enter" || event.key === " ") { event.preventDefault(); select(id); }
    });
    svg.append(group);
    groups[id] = group;
  }

  function select(id) {
    const linked = new Set();
    LINKS.forEach(([from, to], i) => {
      const on = from === id || to === id;
      paths[i].classList.toggle("on", on);
      if (on) linked.add(from === id ? to : from);
    });
    for (const [key, group] of Object.entries(groups)) {
      group.classList.toggle("on", key === id);
      group.classList.toggle("linked", linked.has(key));
      group.setAttribute("aria-pressed", String(key === id));
    }
    const node = NODES[id];
    const row = (term, value) => el("div", {}, el("dt", { textContent: term }), el("dd", { textContent: value }));
    $("ar-panel").replaceChildren(
      el("h3", { textContent: node.label }),
      el("p", { textContent: node.text }),
      el("dl", {},
        row("Droits", node.right),
        row("Échange avec", [...linked].map((key) => NODES[key].label).join(", ")),
        row("Code", node.src)),
    );
  }
  select("helper");
}

// --- Commandes ---

function initCommands() {
  const plain = (text) => text.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();
  const rows = COMMANDS.map(([command, text]) => ({
    key: plain(`${command} ${text}`),
    row: el("li", {}, el("code", { textContent: command }), el("span", { textContent: text }), copyButton(command)),
  }));
  $("cm-list").append(...rows.map(({ row }) => row));
  const filter = $("cm-filter");
  const apply = () => {
    const words = plain(filter.value).split(/\s+/).filter(Boolean);
    let shown = 0;
    for (const { key, row } of rows) {
      row.hidden = !words.every((word) => key.includes(word));
      shown += row.hidden ? 0 : 1;
    }
    $("cm-status").textContent = shown ? `${shown} sur ${rows.length}` : "Aucune commande ne correspond.";
  };
  filter.addEventListener("input", apply);
  apply();
}

for (const button of document.querySelectorAll("[data-copy]")) {
  button.replaceWith(copyButton($(button.dataset.copy).textContent));
}
initTreemap();
initAttribution();
initCleanup();
initArchitecture();
initCommands();
