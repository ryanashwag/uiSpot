// Draws what Rust says (src/view.rs) and passes clicks back to it.
// Song and playlist names come from the internet: they only ever go into textContent.
"use strict";

const { invoke, convertFileSrc } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = (id) => document.getElementById(id);

let view = null;
let songs = [];
let screen = "downloads";
// The playlist whose songs are showing, if any.
let openList = null;
const tiles = [];
const dark = matchMedia("(prefers-color-scheme: dark)");

function el(tag, cls, text) {
  const node = document.createElement(tag);
  if (cls) node.className = cls;
  if (text !== undefined) node.textContent = text;
  return node;
}

function button(text, label, action) {
  const node = el("button", "", text);
  node.type = "button";
  node.setAttribute("aria-label", label);
  node.addEventListener("click", (event) => {
    event.stopPropagation();
    action();
  });
  return node;
}

function art(path, version) {
  const box = el("div", "art", "♪");
  if (path) {
    const img = el("img");
    img.alt = "";
    img.src = convertFileSrc(path) + (version ? `?v=${version}` : "");
    img.addEventListener("error", () => img.remove());
    box.append(img);
  }
  return box;
}

// ---- Play and Show in folder, on saved songs

const ICONS = {
  play: '<path class="solid" d="M4 2.5v11l9-5.5z"/>',
  folder: '<path d="M1.5 3.5h4.5l1.5 2h7v7.5h-13z"/>',
};

function iconButton(name, text, label, action) {
  const node = button("", label, action);
  node.title = text;
  if (name === "play") node.className = "primary";
  // Constant markup only; nothing from outside goes in here.
  node.innerHTML = `<svg viewBox="0 0 16 16" aria-hidden="true">${ICONS[name]}</svg>`;
  return node;
}

// ---- Downloads

function songTile(song) {
  const node = el("li", "tile" + (song.error ? " failed" : ""));
  const cover = art(song.cover);
  if (song.active) {
    const bar = el("div", "bar");
    bar.style.width = `${song.progress * 100}%`;
    cover.append(bar);
  }
  const actions = el("div", "actions");
  // Hidden by the list while a job is running.
  const idle = (text, command) => {
    const node = button(text, `${text} ${song.title}`, () => {
      stay = command === "retry";
      invoke(command, { id: song.id });
    });
    node.className = "idle";
    actions.append(node);
  };
  if (song.canRetry) idle("Retry", "retry");
  if (song.canFix) idle("Fix", "fix_open");
  if (song.hasFile && !song.active) {
    const open = (show) => invoke("song_file", { id: song.id, show });
    actions.prepend(
      iconButton("play", "Play", `Play ${song.title}`, () => open(false)),
      iconButton("folder", "Show in folder", `Show ${song.title} in folder`, () => open(true)),
    );
  }
  if (actions.children.length) cover.append(actions);

  const state = el("div", "state", song.status);
  state.title = song.status;
  if (song.error) {
    const explain = () => invoke("explain", { id: song.id });
    cover.addEventListener("click", explain);
    state.addEventListener("click", explain);
    state.tabIndex = 0;
    state.setAttribute("role", "button");
    state.addEventListener("keydown", (e) => { if (e.key === "Enter" || e.key === " ") explain(); });
  }
  const name = el("div", "name", song.title);
  name.title = song.title;
  node.append(cover, name, el("div", "by", song.artists), state);
  return node;
}

function drawSong(index) {
  const song = songs[index];
  const next = songTile(song);
  const old = tiles[index];
  if (filtering && song.canRetry) kept.add(song.id);
  // Before the keyboard is put back: a hidden tile cannot take it.
  next.hidden = filteredOut(song);
  if (old) {
    // Keep the keyboard where it was.
    const focused = old.contains(document.activeElement) && document.activeElement.getAttribute("aria-label");
    old.replaceWith(next);
    if (focused) next.querySelector(`[aria-label="${CSS.escape(focused)}"]`)?.focus();
  } else {
    $("songs").append(next);
  }
  tiles[index] = next;
  drawEmpty();
  drawFilter();
}

// ---- Only the songs that failed

let filtering = false;
// The songs it shows: those that had failed when it was pressed, or have since.
const kept = new Set();
// The job that replaced a row it showed with that row's songs.
let adopting = 0;

const filteredOut = (song) => filtering && !kept.has(song.id);

function drawFilter() {
  const failed = songs.filter((song) => song.canRetry).length;
  const row = $("filter");
  const needed = filtering || (failed > 0 && failed < songs.length);
  if (!needed && row.contains(document.activeElement)) $("query").focus();
  row.hidden = !needed;
  $("show-all").textContent = `All (${songs.length})`;
  $("show-failed").textContent = `Failed (${failed})`;
  $("show-all").setAttribute("aria-pressed", !filtering);
  $("show-failed").setAttribute("aria-pressed", filtering);
}

// Hides tiles rather than building them again.
function setFilter(on) {
  filtering = on;
  adopting = 0;
  kept.clear();
  if (on) for (const song of songs) if (song.canRetry) kept.add(song.id);
  tiles.forEach((tile, i) => { tile.hidden = filteredOut(songs[i]); });
  stopReveal();
  drawFilter();
}

// A new download goes below the earlier ones, so its first song is brought into
// view: when the user started it, or was at the end of the list anyway.
let follow = false;
let revealing;
// Retry and Fix are about a song already in front of the user.
let stay = false;

function followNew(before) {
  if (!view.busy || (before?.busy && before.job === view.job)) return;
  const list = $("songs").parentElement;
  const atEnd = list.clientHeight > 0 && list.scrollTop + list.clientHeight >= list.scrollHeight - 40;
  follow = !stay && (!before?.busy || atEnd);
  stay = false;
}

function stopReveal() {
  follow = false;
  clearTimeout(revealing);
}

function reveal(index) {
  if (!follow || tiles[index].hidden) return;
  follow = false;
  // By name, not by place: rows above it may be gone by then.
  const { id } = songs[index];
  const { job } = view;
  // Once the rest of its songs are there, so that it can go to the top.
  revealing = setTimeout(() => {
    const list = $("songs").parentElement;
    const node = tiles[songs.findIndex((song) => song.id === id)];
    if (view.job !== job || !node || node.hidden || !list.clientHeight) return;
    const [tile, room] = [node, list].map((each) => each.getBoundingClientRect());
    const middle = (tile.top + tile.bottom) / 2;
    if (middle < room.top || middle > room.bottom) list.scrollTop += tile.top - room.top - 4;
  }, 150);
}

function useAudio(url) {
  stay = true;
  invoke("fix_use", { url });
}

// Whoever scrolls away is left there.
for (const act of ["wheel", "pointerdown", "keydown"]) {
  $("songs").parentElement.addEventListener(act, stopReveal, { passive: true });
}

function drawEmpty() {
  $("songs-clear").hidden = !songs.length || Boolean(view?.busy);
  $("no-songs").hidden = songs.length > 0;
  $("no-songs").textContent = view?.busy
    ? "Looking up songs…"
    : "No songs yet. Paste a link above and press Download.";
}

// ---- The box: links and names go to Rust, names come back as a list to pick from.

let highlighted = 0;
let drawnResults = "";
// Something was sent off, though its list may not be on screen yet.
let asked = false;

const announce = (text) => { $("announce").textContent = text; };

function emptyBox() {
  $("query").value = "";
  $("download").disabled = true;
}

function taken(answer) {
  const inBox = document.activeElement === $("query");
  if (answer.clear) emptyBox();
  if (answer.announce) announce(answer.announce);
  if (answer.asking && inBox) focusAsk();
}

function closeSearch() {
  if (view.search.open || asked) invoke("search_close");
  asked = false;
}

async function pick(url) {
  taken(await invoke("search_pick", { url }));
  $("query").focus();
}

function highlight(index) {
  const options = $("results").children;
  highlighted = Math.max(0, Math.min(index, options.length - 1));
  [...options].forEach((option, i) => option.setAttribute("aria-selected", i === highlighted));
  const current = options[highlighted];
  if (current) {
    $("query").setAttribute("aria-activedescendant", current.id);
    current.scrollIntoView({ block: "nearest" });
  } else {
    $("query").removeAttribute("aria-activedescendant");
  }
}

function drawSearch() {
  const { search } = view;
  const open = search.open && screen === "downloads" && !view.fix.open;
  $("picker").hidden = !open;
  $("query").setAttribute("aria-expanded", open);
  $("search-status").textContent = search.status;
  $("search-status").hidden = !search.status;
  const key = JSON.stringify(search.results);
  if (key !== drawnResults) {
    // A cover arriving must not move the highlight.
    const same = $("results").dataset.urls === search.results.map((hit) => hit.url).join();
    drawnResults = key;
    $("results").dataset.urls = search.results.map((hit) => hit.url).join();
    $("results").replaceChildren(...search.results.map((hit, i) => {
      const row = el("li");
      row.id = `result-${i}`;
      row.setAttribute("role", "option");
      const what = el("div", "grow");
      const details = [hit.artists, hit.album].filter(Boolean).join(" · ");
      what.append(el("div", "", hit.title), el("small", "", details));
      row.title = `${hit.title} · ${details}`;
      row.append(art(hit.cover), what, el("span", "muted", hit.length));
      // Keeps the keyboard in the box.
      row.addEventListener("mousedown", (e) => e.preventDefault());
      row.addEventListener("mousemove", () => highlight(i));
      row.addEventListener("click", () => pick(hit.url));
      return row;
    }));
    highlight(same ? highlighted : 0);
  }
  if (!open) $("query").removeAttribute("aria-activedescendant");
}

async function submit() {
  const { search } = view;
  // With the list open nothing happens until a song is picked.
  if (search.open && (search.results.length || search.status === "Searching…")) return;
  if (!$("query").value.trim()) return;
  asked = true;
  taken(await invoke("download", { query: $("query").value }));
}

$("query").addEventListener("keydown", (e) => {
  if (!(view.search.open || asked) || e.isComposing) return;
  if (e.key === "Escape") {
    e.stopPropagation();
    e.preventDefault();
    closeSearch();
  } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
    e.preventDefault();
    highlight(highlighted + (e.key === "ArrowDown" ? 1 : -1));
  } else if (e.key === "Enter" && view.search.results.length) {
    e.preventDefault();
    if (!e.repeat) pick(view.search.results[highlighted].url);
  }
});
$("query").addEventListener("input", closeSearch);
// A one-line box would drop the line breaks and glue a pasted list together.
$("query").addEventListener("paste", (e) => {
  const text = e.clipboardData.getData("text");
  if (!/[\r\n]/.test(text)) return;
  e.preventDefault();
  document.execCommand("insertText", false, text.trim().replace(/\s*[\r\n]+\s*/g, " "));
});
document.addEventListener("pointerdown", (e) => {
  if (!e.target.closest("#download-form")) closeSearch();
});
$("download-form").addEventListener("focusout", (e) => {
  if (e.relatedTarget && !$("download-form").contains(e.relatedTarget)) closeSearch();
});

// ---- The question before an artist is downloaded

// The question whose picture is showing.
let drawnAsk = { number: 0, cover: null, since: 0 };

// The card itself and none of its buttons: Enter, pressed for the next link,
// must not say yes to every song of an artist.
function focusAsk() {
  if ($("ask").offsetParent) $("ask").focus();
}

function drawAsk() {
  const card = view.ask;
  const held = $("ask").contains(document.activeElement);
  const fresh = Boolean(card) && card.number !== drawnAsk.number;
  $("ask").hidden = !card;
  if (card) {
    if (fresh || card.cover !== drawnAsk.cover) $("ask-cover").replaceChildren(art(card.cover));
    const title = `Download everything by ${card.name || "this artist"}?`;
    if ($("ask-title").textContent !== title) $("ask-title").textContent = title;
    if ($("ask-line").textContent !== card.line) $("ask-line").textContent = card.line;
    $("ask-line").hidden = !card.line;
    $("ask-yes").textContent = view.busy ? "Add everything" : "Download everything";
    $("ask-yes").hidden = card.offline;
    $("ask-again").hidden = !card.offline;
    $("ask-more").textContent = card.more;
  }
  const since = fresh ? performance.now() : drawnAsk.since;
  drawnAsk = { number: card?.number ?? 0, cover: card?.cover ?? null, since };
  // The keyboard moves on only from the card before it, or from a button that is gone.
  if (held && !card) $("query").focus();
  else if (held && (fresh || document.activeElement.hidden)) focusAsk();
}

async function answer(yes) {
  // The second click of a double click is not meant for the question after it.
  if (!view.ask || performance.now() - drawnAsk.since < 600) return;
  taken(await invoke("ask_answer", { number: view.ask.number, yes }));
}

$("ask-yes").addEventListener("click", () => answer(true));
$("ask-no").addEventListener("click", () => answer(false));
$("ask-again").addEventListener("click", () => invoke("ask_again", { number: view.ask.number }));
$("ask").addEventListener("keydown", (e) => {
  if (e.key !== "Escape") return;
  e.preventDefault();
  e.stopPropagation();
  answer(false);
});

// ---- Up next

let queue = { items: [], paused: false };
const queueRows = new Map(); // id -> { key, node }

function queueRow(item) {
  const node = el("li");
  const what = el("div", "grow");
  const name = el("div", "", item.name);
  const detail = el("small", "", item.detail);
  name.title = item.name;
  detail.title = item.detail;
  what.append(name, detail);
  const remove = button("✕", `Remove ${item.name} from the queue`, () => invoke("queue_remove", { id: item.id }));
  remove.className = "remove";
  node.append(art(item.cover), what, remove);
  return node;
}

function drawQueue() {
  const { items, paused } = queue;
  const list = $("queue-rows");
  // Where the keyboard is, to put it back after rows move.
  const held = $("queue").contains(document.activeElement) ? document.activeElement : null;
  const at = [...list.children].findIndex((row) => row.contains(held));

  $("queue").hidden = items.length === 0;
  $("queue-count").textContent = items.length;
  $("queue-paused").hidden = !paused;

  const nodes = items.map((item) => {
    const key = JSON.stringify(item);
    let row = queueRows.get(item.id);
    if (row?.key !== key) queueRows.set(item.id, (row = { key, node: queueRow(item) }));
    return row.node;
  });
  for (const id of queueRows.keys()) {
    if (!items.some((item) => item.id === id)) queueRows.delete(id);
  }
  const same = nodes.length === list.children.length && nodes.every((node, i) => node === list.children[i]);
  if (!same) list.replaceChildren(...nodes);

  if (!held) return;
  if (held.isConnected && !held.closest("[hidden]")) {
    if (document.activeElement !== held) held.focus();
    return;
  }
  // The row under the keyboard is gone: take the one now in its place.
  const label = held.getAttribute("aria-label");
  const next =
    list.querySelector(`[aria-label="${CSS.escape(label)}"]`) ??
    list.children[Math.min(Math.max(at, 0), list.children.length - 1)]?.querySelector("button");
  (next ?? $("query")).focus();
}

// ---- Fix match and playlists: rebuilt only when what they show changes.

let drawnMatches = "";
function drawMatches() {
  const fix = view.fix;
  const key = JSON.stringify(fix.matches);
  if (key === drawnMatches) return;
  drawnMatches = key;
  $("matches").replaceChildren(...fix.matches.map((match) => {
    const row = el("li");
    const what = el("div", "grow" + (match.official ? " official" : ""));
    what.append(el("div", "", match.title), el("small", "", (match.official ? "✓ Official · " : "") + match.by));
    const length = el("div", `length off${match.off}`);
    length.append(el("div", "", match.length), el("small", "", match.difference));
    row.append(
      what,
      length,
      button("Listen", `Listen to ${match.title}`, () => invoke("fix_listen", { url: match.url })),
      button("Use", `Use ${match.title}`, () => useAudio(match.url)),
    );
    return row;
  }));
}

// The picture of a playlist: its own, four side by side, or a heart for Liked Songs.
function listArt(card) {
  if (card.heart) return el("div", "art heart", "♥");
  if (card.mosaic.length !== 4) return art(card.cover, card.version);
  const box = el("div", "art mosaic");
  box.append(...card.mosaic.map((path) => {
    const img = el("img");
    img.alt = "";
    img.src = convertFileSrc(path) + (card.version ? `?v=${card.version}` : "");
    return img;
  }));
  return box;
}

// The date in the user's own format, with the year if it is another one.
function importedOn(seconds) {
  const date = new Date(seconds * 1000);
  const year = date.getFullYear() === new Date().getFullYear() ? undefined : "numeric";
  return `From a file, ${date.toLocaleDateString(undefined, { day: "numeric", month: "short", year })}`;
}

let drawnLists = "";
function drawLists() {
  const { cards } = view.playlists;
  const key = JSON.stringify([cards, view.busy]);
  if (key === drawnLists) return;
  drawnLists = key;
  const focused = $("lists").contains(document.activeElement) && document.activeElement.getAttribute("aria-label");
  $("lists").replaceChildren(...cards.map((card) => {
    const node = el("li", "tile");
    const name = el("div", "name", card.name);
    name.title = card.name;
    const state = el("div", "state" + (card.hasNew ? " new" : card.problem ? " problem" : ""), card.info);
    state.title = card.info;
    const sync = button("Sync", `Sync ${card.name}`, async () => {
      if (await invoke("list_sync", { url: card.url })) show("downloads");
    });
    sync.disabled = view.busy;
    const line = el("div", "line");
    line.append(sync, button("Remove", `Remove ${card.name}`, () => invoke("list_remove", { url: card.url })));
    const open = button("", `Show the songs in ${card.name}`, () => showList(card.url));
    open.className = "open";
    open.append(listArt(card), name, state);
    if (card.imported) open.append(el("div", "state", importedOn(card.imported)));
    node.append(open, line);
    return node;
  }));
  if (focused) $("lists").querySelector(`[aria-label="${CSS.escape(focused)}"]`)?.focus();
}

let drawnList = "";
// The songs of the open list that are not saved: { song, end, key }.
let missing = [];
async function drawList(card) {
  $("list-name").textContent = card.name;
  $("list-name").title = card.name;
  $("list-info").textContent = card.info;
  $("list-sync").disabled = view.busy;
  // The songs only change when a check ends, which changes what the card says.
  const key = JSON.stringify([card.url, card.info, card.version, card.checking]);
  if (key === drawnList) return;
  drawnList = key;
  const found = await invoke("list_songs", { url: card.url });
  if (key !== drawnList) return;
  $("no-list-songs").hidden = found.length > 0;
  $("no-list-songs").textContent = card.checking ? "Reading the playlist…" : "No songs to show.";
  missing = [];
  const at = document.activeElement.closest("#list-songs li")?.dataset.id;
  $("list-songs").replaceChildren(...found.map((song, i) => {
    const row = el("li");
    row.dataset.id = song.id;
    const what = el("div", "grow");
    what.append(el("div", "", song.title), el("small", "", song.artists));
    const number = el("span", "number", i + 1);
    const end = el("div", "end");
    row.append(number, what, end);
    if (!song.have) missing.push({ song, end, key: "" });
    if (song.have) {
      row.className = "saved";
      end.append(el("span", "muted", "Saved"));
      const open = (show) => invoke("list_file", { url: card.url, id: song.id, show });
      const play = button("", `Play ${song.title}`, () => open(false));
      play.className = "primary";
      play.innerHTML = `<svg viewBox="0 0 16 16" aria-hidden="true">${ICONS.play}</svg> Play`;
      const acts = el("div", "acts");
      acts.append(play, iconButton("folder", "Show in folder", `Show ${song.title} in folder`, () => open(true)));
      end.append(acts);
    }
    return row;
  }));
  drawMissing();
  // The keyboard stays with its song, on what it says if there is no button.
  const same = at && [...$("list-songs").children].find((row) => row.dataset.id === at);
  if (same) (same.querySelector("button") ?? same.querySelector(".end span"))?.focus();
}

// Once per frame at most: a long list hears about thousands of songs at once.
let missingDue = 0;
function drawMissingSoon() {
  missingDue ||= requestAnimationFrame(() => { missingDue = 0; drawMissing(); });
}

// What each song that is not saved says: how its download is going, or a button.
function drawMissing() {
  if (!openList || !missing.length) return;
  const known = new Map(songs.map((song) => [song.id, song]));
  const waiting = new Set(queue.items.map((item) => item.url));
  for (const row of missing) {
    const { song, end } = row;
    const now = known.get(song.id);
    // "Saved" may be about a file from before, unless it is from the latest
    // download, which the list has yet to be told about.
    const latest = now?.job === view.job && !now.canRetry && (view.busy || view.playlists.checking);
    const going = now?.active || latest;
    const text = going ? now.status : waiting.has(song.id) || queue.running === song.id ? "Waiting" : "";
    const error = text ? "" : now?.error ?? "";
    const key = JSON.stringify([text, error]);
    if (key === row.key) continue;
    row.key = key;
    const held = end.contains(document.activeElement);
    const state = el("span", text ? "muted" : "danger", text || "Failed");
    state.title = error;
    state.tabIndex = -1;
    let pressed = false;
    const get = button("Download", `Download ${song.title}`, () => {
      if (pressed) return;
      pressed = true;
      announce(`Added ${song.title} to the downloads.`);
      invoke("list_download", { url: openList, id: song.id });
    });
    const box = el("div", "get");
    if (text || error) box.append(state);
    if (!text) box.append(get);
    end.replaceChildren(box);
    if (!held) continue;
    // The keyboard stays in this row.
    (text ? state : get).focus();
  }
}

function showList(url) {
  openList = url;
  drawnList = "";
  missing = [];
  $("list-songs").replaceChildren();
  $("no-list-songs").hidden = true;
  draw(view);
  $("list-back").focus();
  invoke("list_open", { url });
}

function closeList() {
  openList = null;
  draw(view);
}

// ---- Importing playlists from a file

// The largest file taken. Also in src/import.rs.
const FILE_LIMIT = 50 * 1024 * 1024;
// `turn` counts the files, so that the answer about an earlier one is dropped.
const importing = { open: false, step: "start", error: "", number: 0, turn: 0 };

const songCount = (n) => `${n} ${n === 1 ? "song" : "songs"}`;

function drawImport() {
  const { open, step, error } = importing;
  $("import").hidden = !open;
  for (const part of ["start", "reading", "pick"]) $(`import-${part}`).hidden = step !== part;
  $("import-title").textContent = step === "pick" ? "Which playlists?" : "Import private playlists and Liked Songs";
  if ($("import-error").textContent !== error) $("import-error").textContent = error;
  $("no-lists").hidden = open || view.playlists.cards.length > 0;
}

function importStep(step, error = "") {
  const held = $("import").contains(document.activeElement) || document.activeElement === document.body;
  importing.step = step;
  importing.error = error;
  drawImport();
  // Its buttons come and go: the keyboard stays with the card.
  if (held && importing.open && screen === "playlists") $("import").focus();
}

function openImport() {
  if (screen !== "playlists" || openList || view.fix.open) show("playlists");
  if (!importing.open) {
    importing.open = true;
    importStep("start");
  }
  $("import").parentElement.scrollTop = 0;
  $("import").focus();
}

function closeImport() {
  importing.turn += 1;
  importing.open = false;
  invoke("import_cancel");
  drawImport();
  if (screen === "playlists") $("import-open").focus();
}

// Reads one file. `ask` hands it to Rust and returns what was found in it.
async function readImport(ask) {
  const turn = ++importing.turn;
  importStep("reading");
  announce("Reading the file…");
  let answer;
  try {
    answer = await ask();
  } catch {
    answer = { error: "That file could not be read.", lists: [] };
  }
  if (turn !== importing.turn || !answer) return;
  if (answer.error) return importStep("start", answer.error);
  if (!answer.lists.length) return importStep("start");
  importing.number = answer.number;
  if (answer.lists.length === 1) return addImported([0]);
  $("import-found").textContent = `Found in ${answer.file}`;
  $("import-lists").replaceChildren(...answer.lists.map((list) => {
    const box = el("input");
    box.type = "checkbox";
    box.checked = true;
    box.addEventListener("change", drawChosen);
    const more = songCount(list.songs) + (list.here ? " · already here, will be updated" : "");
    const label = el("label");
    label.append(box, el("span", "grow", list.name), el("small", "muted", more));
    const row = el("li");
    row.append(label);
    return row;
  }));
  drawChosen();
  importStep("pick");
  announce(`Which playlists? ${answer.lists.length} found.`);
}

const boxes = () => [...$("import-lists").querySelectorAll("input")];

function drawChosen() {
  const chosen = boxes().filter((box) => box.checked).length;
  $("import-add").textContent = `Add ${chosen} ${chosen === 1 ? "playlist" : "playlists"}`;
  $("import-add").disabled = !chosen;
  $("import-all").textContent = chosen === boxes().length ? "Select none" : "Select all";
}

// By their places in the file only; Rust has the rest.
async function addImported(chosen) {
  const turn = importing.turn;
  try {
    await invoke("import_add", { number: importing.number, chosen });
  } catch (why) {
    if (turn === importing.turn) importStep("start", String(why));
    return;
  }
  if (turn === importing.turn) closeImport();
}

async function chooseImport() {
  const number = await invoke("import_pick");
  if (number === null || !importing.open) return;
  readImport(() => invoke("import_read", { number }));
}

function dropImport(file) {
  if (file.size > FILE_LIMIT) {
    importing.turn += 1;
    invoke("import_cancel");
    return importStep("start", "That file is too big for uiSpot to read.");
  }
  readImport(async () => {
    const turn = importing.turn;
    const bytes = new Uint8Array(await file.arrayBuffer());
    if (turn !== importing.turn) return null;
    const headers = { "x-file-name": encodeURIComponent(file.name.toWellFormed()) };
    return invoke("import_drop", bytes, { headers });
  });
}

// A file dropped anywhere must never replace the page. Text and links can still
// be dropped into the boxes.
const elementOf = (target) => (target instanceof Element ? target : target.parentElement);
const takesDrop = (target) => importing.open && screen === "playlists" && Boolean(elementOf(target)?.closest("#playlists"));

for (const act of ["dragenter", "dragover", "drop"]) {
  document.addEventListener(act, (e) => {
    const files = e.dataTransfer.types.includes("Files");
    if (!files && elementOf(e.target)?.closest("input[type=text]")) return;
    e.preventDefault();
    const takes = files && takesDrop(e.target);
    e.dataTransfer.dropEffect = takes ? "copy" : "none";
    $("playlists").classList.toggle("dropping", takes && act !== "drop");
    if (takes && act === "drop" && e.dataTransfer.files[0]) dropImport(e.dataTransfer.files[0]);
  });
}
document.addEventListener("dragleave", (e) => {
  if (!e.relatedTarget) $("playlists").classList.remove("dropping");
});
// A cover dragged by mistake is not a file to import.
document.addEventListener("dragstart", (e) => {
  if (e.target.tagName === "IMG") e.preventDefault();
});

$("import-open").addEventListener("click", openImport);
$("import-offer").addEventListener("click", openImport);
$("import-close").addEventListener("click", closeImport);
$("import-no").addEventListener("click", closeImport);
$("open-exportify").addEventListener("click", () => invoke("open_exportify"));
$("import-choose").addEventListener("click", chooseImport);
$("import-add").addEventListener("click", () => {
  const chosen = boxes().flatMap((box, i) => (box.checked ? [i] : []));
  importStep("reading");
  addImported(chosen);
});
$("import-all").addEventListener("click", () => {
  const all = boxes().some((box) => !box.checked);
  for (const box of boxes()) box.checked = all;
  drawChosen();
});

// ---- The message at the bottom

let copied;

function resetCopy() {
  clearTimeout(copied);
  $("copy-details").textContent = "Copy details";
}

async function copyDetails() {
  // By number: two failures can read the same.
  const number = view.copyable;
  let said = "Copied";
  try {
    const text = await invoke("copy_details", { number });
    if (!text) return;
    await navigator.clipboard.writeText(text);
  } catch {
    said = "Could not copy";
  }
  // Something else may be showing by now.
  if (view.copyable !== number) return;
  resetCopy();
  $("copy-details").textContent = said;
  // Emptied first, or the same words are not read out a second time.
  announce("");
  setTimeout(() => announce(said), 50);
  copied = setTimeout(resetCopy, 2000);
}

// ---- Everything else

function applyTheme() {
  const theme = view?.theme ?? "system";
  const isDark = theme === "dark" || (theme === "system" && dark.matches);
  document.documentElement.dataset.theme = isDark ? "dark" : "light";
}

const EXAMPLES = {
  "artist-title": "Daft Punk - One More Time",
  "title-artist": "One More Time - Daft Punk",
  "title": "One More Time",
  "artist-folder": "Daft Punk\\One More Time",
  "artist-album-folder": "Daft Punk\\Discovery\\One More Time",
};

function draw(next) {
  const before = view;
  view = next;
  const { fix, playlists, busy } = view;

  applyTheme();
  const fixShown = screen === "downloads" && fix.open;
  const card = playlists.cards.find((c) => c.url === openList);
  if (!card) openList = null;
  const listShown = screen === "playlists" && Boolean(card);
  for (const id of ["downloads", "spotify", "playlists", "settings"]) $(id).hidden = screen !== id || fixShown || listShown;
  $("playlist").hidden = !listShown;
  $("fix").hidden = !fixShown;
  for (const nav of document.querySelectorAll(".nav")) {
    if (nav.dataset.screen === screen) nav.setAttribute("aria-current", "page");
    else nav.removeAttribute("aria-current");
  }
  document.querySelector(".working").hidden = !busy;

  $("folder").textContent = view.folder;
  $("folder-name").textContent = view.folder.split("\\").filter(Boolean).pop() ?? view.folder;
  $("folder-name").title = view.folder;

  for (const id of ["format", "quality", "name", "theme", "scale"]) $(id).value = view[id];
  for (const id of ["lyrics", "overwrite", "notify"]) $(id).checked = view[id];
  $("newversions").checked = view.tellNew;
  const original = view.format === "original";
  $("format").title = original ? "Keeps YouTube's sound as it is, in an m4a file" : "";
  $("example").textContent = `Example: ${EXAMPLES[view.name]}.${original ? "m4a" : view.format}`;
  $("quality").disabled = original;
  $("quality-note").textContent = original
    ? "Not used while the format is Original quality, which keeps YouTube's sound as it is."
    : "Ignored for flac and wav. No choice sounds better than the YouTube source.";

  $("query").placeholder = busy
    ? "Add another link or song name"
    : "Paste a Spotify link or type a song name";
  $("download").textContent = busy ? "Add" : "Download";
  $("download").disabled = !$("query").value.trim();
  drawSearch();
  $("status").textContent = view.status;
  $("status").title = view.status;
  $("summary").textContent = busy ? view.summary : "";
  $("cancel").hidden = !busy;
  $("cancel").disabled = view.cancelling;
  $("retry-failed").hidden = busy || !view.hasRetryable;
  $("progress").hidden = !busy;
  $("progress").value = view.progress;

  // A new download is not hidden behind the filter. Nor is it needed once a
  // job has ended with nothing left that failed.
  const fresh = before && before.askedJob !== view.askedJob;
  const mended = before?.busy && !busy && !songs.some((song) => song.canRetry);
  if (filtering && (fresh || mended)) setFilter(false);
  if (!busy) adopting = 0;

  followNew(before);
  // The buttons on each song depend on whether a job is running.
  $("songs").classList.toggle("busy", busy || fix.open);
  drawEmpty();

  $("fix-title").textContent = `Fix: ${fix.title}`;
  $("fix-song").textContent = fix.artists + (fix.length ? ` · ${fix.length}` : "");
  $("fix-status").textContent = fix.status;
  $("fix-status").classList.toggle("danger", fix.failed);
  $("fix-status").hidden = fix.matches.length > 0;
  $("link-error").textContent = fix.linkError;
  if (fix.open && !before?.fix.open) $("fix-link").value = "";
  $("use-link").disabled = !$("fix-link").value.trim();
  drawMatches();

  const { spotify } = view;
  $("found").hidden = !spotify.title;
  $("not-found").hidden = Boolean(spotify.title);
  $("not-found").textContent = spotify.finding ? "Checking the Spotify app…" : spotify.status;
  if (!before || before.spotify.cover !== spotify.cover) $("found-cover").replaceChildren(art(spotify.cover));
  $("found-heading").textContent = spotify.heading;
  $("found-title").textContent = spotify.title;
  $("found-details").textContent = spotify.details;
  $("found-status").textContent = spotify.status;
  $("found-status").classList.toggle("danger", spotify.failed);
  $("found-download").disabled = !spotify.ready;
  $("found-download").textContent = busy ? "Add to queue" : "Download it";
  $("spotify-find").disabled = spotify.finding;

  $("list-message").textContent = playlists.message;
  drawImport();
  $("check-all").disabled = playlists.checking || !playlists.cards.length;
  $("sync-all").disabled = busy || !playlists.cards.length;
  $("add").disabled = !$("list-link").value.trim();
  drawLists();
  if (listShown) {
    drawList(card);
    drawMissingSoon();
  }

  $("settings-error").textContent = view.settingsError;
  $("busy-note").hidden = !busy;
  // Opening the download page does not disturb a download.
  const out = view.newer ? `uiSpot ${view.newer} is out. You have ${view.version}.` : "";
  $("update").disabled = busy && !view.newer;
  $("update").textContent = view.newer
    ? "Get it"
    : view.updateReady ? "Install update" : view.localUpdates ? "Update" : "Get updates";
  $("update").classList.toggle("primary", view.updateReady);
  $("update-status").textContent = view.updateStatus || out;
  $("new-dot").hidden = !view.newer;

  // The ordinary message waits behind any other, and the notice behind both.
  const message = view.detail || view.note;
  $("message").hidden = !message;
  if ($("detail").textContent !== message) $("detail").textContent = message;
  if (before?.detail !== view.detail || before.copyable !== view.copyable) resetCopy();
  $("copy-details").hidden = !view.copyable;
  $("import-offer").hidden = !view.canImport;
  const held = $("new-version").contains(document.activeElement);
  $("new-version").hidden = !view.notice;
  if (view.notice) {
    $("new-title").textContent = `uiSpot ${view.newer} is out.`;
    $("new-have").textContent = `You have ${view.version}.`;
    if (!before?.notice) announce(out);
  } else if (held) {
    $("query").focus();
  }
  drawAsk();
}

function show(name) {
  if (view.fix.open) invoke("fix_close");
  const opened = name !== screen;
  if (opened && screen === "spotify") invoke("spotify_leave");
  if (opened) closeSearch();
  screen = name;
  openList = null;
  draw(view);
  if (opened && name === "playlists") invoke("lists_opened");
  if (opened && name === "spotify") invoke("spotify_find");
}

for (const nav of document.querySelectorAll(".nav")) {
  nav.addEventListener("click", () => show(nav.dataset.screen));
}
for (const control of document.querySelectorAll("[data-setting]")) {
  control.addEventListener("change", () => {
    const key = control.dataset.setting;
    const value = control.type === "checkbox" ? control.checked : key === "scale" ? Number(control.value) : control.value;
    invoke("set_setting", { change: { key, value } });
  });
}
$("format").addEventListener("change", () => invoke("set_setting", { change: { key: "format", value: $("format").value } }));

$("download-form").addEventListener("submit", (e) => {
  e.preventDefault();
  submit();
});
$("add-form").addEventListener("submit", async (e) => {
  e.preventDefault();
  const added = await invoke("list_add", { link: $("list-link").value });
  if (added === "no") return;
  $("list-link").value = "";
  draw(view);
  if (added === "liked") openImport();
});
$("link-form").addEventListener("submit", (e) => {
  e.preventDefault();
  if ($("fix-link").value.trim()) useAudio($("fix-link").value);
});
for (const [input, send] of [["query", "download"], ["list-link", "add"], ["fix-link", "use-link"]]) {
  $(input).addEventListener("input", () => {
    $(send).disabled = !$(input).value.trim();
    if (input === "fix-link") $("link-error").textContent = "";
  });
}

for (const [id, command] of [
  ["queue-clear", "queue_clear"], ["queue-start", "queue_start"], ["retry-failed", "retry_failed"], ["fix-back", "fix_close"], ["dismiss", "dismiss"],
  ["open-folder", "open_folder"], ["choose-folder", "choose_folder"], ["check-all", "lists_check"],
  ["spotify-find", "spotify_find"],
]) {
  $(id).addEventListener("click", () => invoke(command));
}
$("copy-details").addEventListener("click", copyDetails);
$("show-all").addEventListener("click", () => setFilter(false));
$("show-failed").addEventListener("click", () => { if (!filtering) setFilter(true); });
// The button goes away with the list, so the keyboard moves on.
$("songs-clear").addEventListener("click", async () => {
  await invoke("songs_clear");
  $("query").focus();
});
// Names the job it was pressed for, so a late one cannot stop the next.
$("cancel").addEventListener("click", () => invoke("cancel", { job: view.job }));
$("update").addEventListener("click", () => {
  invoke(view.newer ? "get_new_version" : view.updateReady ? "install_update" : "update");
});
$("new-get").addEventListener("click", () => invoke("get_new_version"));
$("new-close").addEventListener("click", () => invoke("dismiss_version"));
$("found-download").addEventListener("click", async () => {
  if (await invoke("spotify_download")) show("downloads");
});
$("list-back").addEventListener("click", closeList);
$("list-sync").addEventListener("click", async () => {
  if (await invoke("list_sync", { url: openList })) show("downloads");
});
$("sync-all").addEventListener("click", async () => {
  if (await invoke("lists_sync")) show("downloads");
});

document.addEventListener("keydown", (e) => {
  // What a browser would do with these makes no sense in an app.
  if (e.key === "F5" || e.key === "F3" || e.key === "F7" || (e.ctrlKey && "rfpgj".includes(e.key.toLowerCase()))) {
    e.preventDefault();
  }
  if (e.key !== "Escape") return;
  if (view.fix.open) invoke("fix_close");
  else if (openList) closeList();
  else if (screen === "playlists" && importing.open) closeImport();
  else if (screen !== "downloads") show("downloads");
});
// Keep the Copy and Paste menu only where there is text to copy or paste.
document.addEventListener("contextmenu", (e) => {
  if (!e.target.closest("input[type=text], #detail, .path")) e.preventDefault();
});
dark.addEventListener("change", applyTheme);

function songChanged({ index, row }) {
  // Its songs, also those that were listed already.
  if (adopting && adopting === view?.job) kept.add(row.id);
  // The download that it was last part of.
  songs[index] = { ...row, job: view?.busy ? view.job : songs[index]?.job };
  drawSong(index);
  reveal(index);
}

function songRemoved(index) {
  const [gone] = songs.splice(index, 1);
  for (const tile of tiles.splice(index, 1)) tile.remove();
  clearTimeout(revealing);
  // A link that failed before has worked now: show its songs in its place.
  if (kept.delete(gone?.id)) adopting = view.job;
  drawEmpty();
  drawFilter();
}

async function start() {
  // Listen first, so nothing is missed while the snapshot is on its way.
  await listen("view", (e) => draw(e.payload));
  await listen("queue", (e) => {
    queue = e.payload;
    drawQueue();
    drawMissingSoon();
  });
  await listen("songs-cleared", () => {
    songs = [];
    tiles.length = 0;
    $("songs").replaceChildren();
    setFilter(false);
    drawEmpty();
  });
  await listen("song", (e) => {
    songChanged(e.payload);
    drawMissingSoon();
  });
  await listen("song-removed", (e) => songRemoved(e.payload));
  const now = await invoke("snapshot");
  songs = now.songs;
  songs.forEach((_, i) => drawSong(i));
  queue = now.queue;
  draw(now.view);
  drawQueue();
  await invoke("ready");
  $("query").focus();
}
start();
