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
  if (!view.busy && !view.fix.open) {
    if (song.canRetry) actions.append(button("Retry", `Retry ${song.title}`, () => invoke("retry", { id: song.id })));
    if (song.canFix) actions.append(button("Fix", `Fix ${song.title}`, () => invoke("fix_open", { id: song.id })));
  }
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
    const explain = () => invoke("explain", { text: `${song.title}: ${song.error}` });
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
  const next = songTile(songs[index]);
  const old = tiles[index];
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
}

function drawSongs() {
  songs.forEach((_, i) => drawSong(i));
  drawEmpty();
}

function drawEmpty() {
  $("no-songs").hidden = songs.length > 0;
  $("no-songs").textContent = view?.busy
    ? "Looking up songs…"
    : "No songs yet. Paste a link above and press Download.";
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
      button("Use", `Use ${match.title}`, () => invoke("fix_use", { url: match.url })),
    );
    return row;
  }));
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
    const state = el("div", "state" + (card.hasNew ? " new" : ""), card.info);
    state.title = card.info;
    const sync = button("Sync", `Sync ${card.name}`, async () => {
      if (await invoke("list_sync", { url: card.url })) show("downloads");
    });
    sync.disabled = view.busy;
    const line = el("div", "line");
    line.append(sync, button("Remove", `Remove ${card.name}`, () => invoke("list_remove", { url: card.url })));
    const open = button("", `Show the songs in ${card.name}`, () => showList(card.url));
    open.className = "open";
    open.append(art(card.cover, card.version), name, state);
    node.append(open, line);
    return node;
  }));
  if (focused) $("lists").querySelector(`[aria-label="${CSS.escape(focused)}"]`)?.focus();
}

let drawnList = "";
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
  $("list-songs").replaceChildren(...found.map((song, i) => {
    const row = el("li");
    const what = el("div", "grow");
    what.append(el("div", "", song.title), el("small", "", song.artists));
    const number = el("span", "number", i + 1);
    const state = el("span", song.have ? "muted" : "new", song.have ? "Saved" : "Not downloaded");
    const end = el("div", "end");
    end.append(state);
    row.append(number, what, end);
    if (song.have) {
      row.className = "saved";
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
}

function showList(url) {
  openList = url;
  drawnList = "";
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
  for (const id of ["lyrics", "overwrite"]) $(id).checked = view[id];
  const original = view.format === "original";
  $("format").title = original ? "Keeps YouTube's sound as it is, in an m4a file" : "";
  $("example").textContent = `Example: ${EXAMPLES[view.name]}.${original ? "m4a" : view.format}`;
  $("quality").disabled = original;
  $("quality-note").textContent = original
    ? "Not used while the format is Original quality, which keeps YouTube's sound as it is."
    : "Ignored for flac and wav. No choice sounds better than the YouTube source.";

  $("query").disabled = busy;
  $("format").disabled = busy;
  $("download").textContent = busy ? "Working…" : "Download";
  $("download").disabled = busy || !$("query").value.trim();
  $("status").textContent = view.status;
  $("status").title = view.status;
  $("summary").textContent = busy ? view.summary : "";
  $("cancel").hidden = !busy;
  $("cancel").disabled = view.cancelling;
  $("retry-failed").hidden = busy || !view.hasRetryable;
  $("progress").hidden = !busy;
  $("progress").value = view.progress;

  // The buttons on each song depend on whether a job is running.
  if (!before || before.busy !== busy || before.fix.open !== fix.open) drawSongs();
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
  $("found-heading").textContent = spotify.heading;
  $("found-title").textContent = spotify.title;
  $("found-details").textContent = spotify.details;
  $("found-status").textContent = spotify.ready && busy ? "You can download it when the current download is done." : spotify.status;
  $("found-status").classList.toggle("danger", spotify.failed);
  $("found-download").disabled = busy || !spotify.ready;
  $("spotify-find").disabled = spotify.finding;

  $("list-message").textContent = playlists.message;
  $("no-lists").hidden = playlists.cards.length > 0;
  $("check-all").disabled = playlists.checking || !playlists.cards.length;
  $("sync-all").disabled = busy || !playlists.cards.length;
  $("add").disabled = !$("list-link").value.trim();
  drawLists();
  if (listShown) drawList(card);

  $("settings-error").textContent = view.settingsError;
  $("busy-note").hidden = !busy;
  $("update").disabled = busy;
  $("update").textContent = view.updateReady ? "Install update" : view.localUpdates ? "Update" : "Get updates";
  $("update").classList.toggle("primary", view.updateReady);
  $("update-status").textContent = view.updateStatus;

  $("message").hidden = !view.detail;
  if ($("detail").textContent !== view.detail) $("detail").textContent = view.detail;
}

function show(name) {
  if (view.fix.open) invoke("fix_close");
  const opened = name !== screen;
  if (opened && screen === "spotify") invoke("spotify_leave");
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
  if (!view.busy) invoke("download", { query: $("query").value });
});
$("add-form").addEventListener("submit", async (e) => {
  e.preventDefault();
  if (await invoke("list_add", { link: $("list-link").value })) {
    $("list-link").value = "";
    draw(view);
  }
});
$("link-form").addEventListener("submit", (e) => {
  e.preventDefault();
  if ($("fix-link").value.trim()) invoke("fix_use", { url: $("fix-link").value });
});
for (const [input, submit] of [["query", "download"], ["list-link", "add"], ["fix-link", "use-link"]]) {
  $(input).addEventListener("input", () => {
    $(submit).disabled = !$(input).value.trim() || (submit === "download" && view.busy);
    if (input === "fix-link") $("link-error").textContent = "";
  });
}

for (const [id, command] of [
  ["cancel", "cancel"], ["retry-failed", "retry_failed"], ["fix-back", "fix_close"], ["dismiss", "dismiss"],
  ["open-folder", "open_folder"], ["choose-folder", "choose_folder"], ["check-all", "lists_check"],
  ["spotify-find", "spotify_find"],
]) {
  $(id).addEventListener("click", () => invoke(command));
}
$("update").addEventListener("click", () => invoke(view.updateReady ? "install_update" : "update"));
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
  else if (screen !== "downloads") show("downloads");
});
// Keep the Copy and Paste menu only where there is text to copy or paste.
document.addEventListener("contextmenu", (e) => {
  if (!e.target.closest("input[type=text], #detail, .path")) e.preventDefault();
});
dark.addEventListener("change", applyTheme);

async function start() {
  // Listen first, so nothing is missed while the snapshot is on its way.
  await listen("view", (e) => draw(e.payload));
  await listen("songs-cleared", () => {
    songs = [];
    tiles.length = 0;
    $("songs").replaceChildren();
    drawEmpty();
  });
  await listen("song", (e) => {
    songs[e.payload.index] = e.payload.row;
    drawSong(e.payload.index);
  });
  await listen("song-removed", (e) => {
    songs.splice(e.payload, 1);
    for (const tile of tiles.splice(e.payload, 1)) tile.remove();
    drawEmpty();
  });
  const now = await invoke("snapshot");
  songs = now.songs;
  draw(now.view);
  await invoke("ready");
  $("query").focus();
}
start();
