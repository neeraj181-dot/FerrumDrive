"use strict";

const paths = {
  home: "M3 10l9-7 9 7v10H3z M9 20v-6h6v6",
  library: "M4 5h5l2 2h9v12H4z",
  folder: "M3 6h6l2 2h10v11H3z",
  clock: "M12 3a9 9 0 1 1 0 18 9 9 0 0 1 0-18z M12 7v5l3 2",
  transfer: "M4 8h15m-4-4 4 4-4 4M20 16H5m4-4 4 4-4 4",
  send: "M3 11l18-7-4 16-5-5-4 3v-5z M8 13l8-5",
  drive: "M5 5h14l2 9v5H3v-5z M3 14h18 M16 17h2",
  shield: "M12 3l8 3v5c0 5-3 8-8 10-5-2-8-5-8-10V6z M9 12l2 2 4-4",
  search: "M16 16l5 5 M18 11a7 7 0 1 1-14 0 7 7 0 1 1 14 0z",
  upload: "M12 16V4m-5 5 5-5 5 5 M4 15v5h16v-5",
  download: "M12 4v12m-5-5 5 5 5-5 M4 16v4h16v-4",
  grid: "M4 4h6v6H4z M14 4h6v6h-6z M4 14h6v6H4z M14 14h6v6h-6z",
  list: "M4 6h16 M4 12h16 M4 18h16",
  close: "M6 6l12 12M18 6 6 18",
  play: "M8 5l11 7-11 7z",
  pause: "M7 5h3v14H7z M14 5h3v14h-3z",
  photo: "M3 4h18v16H3z M3 17l6-6 4 4 3-3 5 5 M14 8h1",
  video: "M3 5h18v14H3z M10 9l5 3-5 3z",
  document: "M5 3h9l5 5v13H5z M14 3v6h5 M8 13h8 M8 17h6",
  project: "M3 6h7l2 2h9v12H3z M8 13l-2 2 2 2m8-4 2 2-2 2",
  fullscreen: "M9 4H4v5m11-5h5v5M4 15v5h5m11-5v5h-5",
  arrow: "M5 12h14m-6-6 6 6-6 6",
  prev: "M6 6v12 M18 6l-9 6 9 6z",
  next: "M18 6v12 M6 6l9 6-9 6z",
  back10: "M12 5a7 7 0 1 1-6.5 9.5 M12 5l-3-2.5 M12 5l-3 2.5",
  fwd10: "M12 5a7 7 0 1 0 6.5 9.5 M12 5l3-2.5 M12 5l3 2.5",
  volume: "M4 9h4l5-4v14l-5-4H4z M17 9a4 4 0 0 1 0 6",
  mute: "M4 9h4l5-4v14l-5-4H4z M17 9l4 6m0-6-4 6",
  minimize: "M5 15h14v4H5z M12 5v7m-3-3 3 3 3-3",
  expand: "M5 15v4h4 M19 9V5h-4 M5 19l6-6 M19 5l-6 6",
  pip: "M3 5h18v14H3z M12 11h7v6h-7z",
  chevronLeft: "M15 6l-6 6 6 6",
  chevronRight: "M9 6l6 6-6 6",
  info: "M12 3a9 9 0 1 1 0 18 9 9 0 0 1 0-18z M12 11v5 M12 8h.01",
};

function icon(name) {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("aria-hidden", "true");
  svg.classList.add("icon");
  const line = document.createElementNS(ns, "path");
  line.setAttribute("d", paths[name] || paths.document);
  svg.append(line);
  return svg;
}

function make(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text != null) node.textContent = text;
  return node;
}

function action(label, symbol, run, variant = "") {
  const button = make("button", variant);
  button.type = "button";
  if (symbol) button.append(icon(symbol));
  if (label) button.append(document.createTextNode(label));
  button.addEventListener("click", run);
  return button;
}

function readLocal(key, fallback = {}) {
  try {
    const val = JSON.parse(localStorage.getItem(key));
    return val && typeof val === "object" ? val : fallback;
  } catch { return fallback; }
}

function writeLocal(key, value) {
  try { localStorage.setItem(key, JSON.stringify(value)); } catch { /* Optional local UI state. */ }
}

const groups = [
  ["Videos", "video", /\.(mp4|mov|m4v|webm|mkv|avi|wmv|mpeg|mpg|ts|ogv)$/i],
  ["Photos", "photo", /\.(png|jpe?g|webp|avif|gif|bmp|ico|tiff?|heic|heif)$/i],
  ["Projects", "project", /\.(zip|7z|rar|tar|gz|blend|psd|aep|prproj|fig|sketch|dwg|dxf|sln|csproj|rs|js|ts|py|html|css|ipynb|flp|als|uproject|unity|kra)$/i],
  ["Documents", "document", /./],
];

function category(file) { return groups.find((group) => group[2].test(file.name)) || groups[3]; }
function isSynced(file) {
  return (!file.sync_state || file.sync_state === "synced") && file.parts === file.uploaded;
}
function complete(file) {
  return isSynced(file) || (Boolean(file.sync_state) && file.sync_state !== "failed");
}
function relPath(file) {
  return file.folder ? `${file.folder}/${file.name}` : file.name;
}
function syncLabel(file) {
  switch (file.sync_state) {
    case "queued": return "Queued for sync";
    case "uploading": return "Syncing to Telegram";
    case "waiting_network": return "Waiting for network";
    case "paused": return "Sync paused";
    case "failed": return "Sync failed";
    default: return file.parts === file.uploaded ? "Encrypted & Synced" : "Upload incomplete";
  }
}
function ownKey(file) { return file.id + ":" + file.size; }

function formatClock(seconds) {
  if (!Number.isFinite(seconds) || seconds < 0) return "0:00";
  const whole = Math.floor(seconds);
  const h = Math.floor(whole / 3600);
  const m = Math.floor((whole % 3600) / 60);
  const s = whole % 60;
  return h > 0
    ? `${h}:${String(m).padStart(2, "0")}:${String(s).padStart(2, "0")}`
    : `${m}:${String(s).padStart(2, "0")}`;
}

function parseMediaInfo(file) {
  const name = file.name;
  const extMatch = /\.([a-z0-9]{1,12})$/i.exec(name);
  const ext = extMatch ? extMatch[1].toUpperCase() : "";
  const base = extMatch ? name.slice(0, extMatch.index) : name;

  const resMatch = /\b(2160p|4k|1440p|1080p|720p|480p)\b/i.exec(base);
  const epMatch = /\b(S\d{1,2}E\d{1,2})\b/i.exec(base);
  const yearMatch = /(?:\b|\()(19\d{2}|20\d{2})(?:\b|\))/.exec(base);

  // Clean display title when delimiters are dots/underscores while keeping exact name in tooltip & details.
  let title = base;
  if ((base.includes(".") && !base.includes(" ")) || (base.includes("_") && !base.includes(" "))) {
    title = base.replace(/[._]+/g, " ").trim();
  }
  if (resMatch) {
    const idx = title.toLowerCase().indexOf(resMatch[1].toLowerCase());
    if (idx > 2) title = title.slice(0, idx).replace(/[\s\-(\[]+$/, "").trim();
  }
  if (!title) title = base;

  const savedMeta = gallery.meta[ownKey(file)] || {};
  let resBadge = savedMeta.resLabel || (resMatch ? (resMatch[1].toUpperCase() === "2160P" ? "4K" : resMatch[1].toUpperCase()) : "");
  if (!resBadge && savedMeta.height) {
    if (savedMeta.height >= 2100) resBadge = "4K";
    else if (savedMeta.height >= 1400) resBadge = "1440p";
    else if (savedMeta.height >= 1000) resBadge = "1080p";
    else if (savedMeta.height >= 700) resBadge = "720p";
  }

  return {
    title,
    ext,
    year: yearMatch ? yearMatch[1] : "",
    episode: epMatch ? epMatch[1].toUpperCase() : "",
    resBadge,
    duration: savedMeta.duration || 0,
    width: savedMeta.width || 0,
    height: savedMeta.height || 0,
  };
}

const gallery = {
  files: [],
  vaultFolders: [],
  page: "vault",
  category: "All",
  folderFilter: "ALL",
  sort: "name",
  layout: "grid",
  limit: 72,
  seen: null,
  fingerprint: "",
  recent: readLocal("fd.cinema.recent"),
  playback: readLocal("fd.cinema.playback"),
  meta: readLocal("fd.cinema.meta"),
  folders: readLocal("fd.cinema.folders", { list: [], map: {} }),
  thumbs: new Map(),
  probedCache: new Set(),
  probingQueue: false,
  local: new Map(),
  selected: null,
  requested: null,
  active: null,
  minimized: false,
  idleTimer: null,
};

if (!Array.isArray(gallery.folders.list)) gallery.folders.list = [];
if (!gallery.folders.map || typeof gallery.folders.map !== "object") gallery.folders.map = {};

function saveFolders() {
  writeLocal("fd.cinema.folders", gallery.folders);
}

function fileFolder(file) {
  return file.folder || "";
}

function trimLocal(items, max) {
  return Object.fromEntries(Object.entries(items).sort((a, b) => (b[1].at || 0) - (a[1].at || 0)).slice(0, max));
}

/* IndexedDB Thumbnail Store */
const thumbDb = (() => {
  let dbPromise = null;
  function openDb() {
    if (dbPromise) return dbPromise;
    dbPromise = new Promise((resolve) => {
      if (!window.indexedDB) { resolve(null); return; }
      const req = indexedDB.open("fd-cinema-db", 1);
      req.onupgradeneeded = () => {
        const db = req.result;
        if (!db.objectStoreNames.contains("thumbs")) db.createObjectStore("thumbs");
      };
      req.onsuccess = () => resolve(req.result);
      req.onerror = () => resolve(null);
    });
    return dbPromise;
  }
  async function loadAll() {
    const db = await openDb();
    if (!db) return;
    return new Promise((resolve) => {
      const tx = db.transaction("thumbs", "readonly");
      const store = tx.objectStore("thumbs");
      const req = store.openCursor();
      let count = 0;
      req.onsuccess = () => {
        const cursor = req.result;
        if (cursor && count < 200) {
          gallery.thumbs.set(cursor.key, cursor.value);
          count++;
          cursor.continue();
        } else {
          resolve();
        }
      };
      req.onerror = () => resolve();
    });
  }
  async function put(key, dataUrl) {
    const db = await openDb();
    if (!db) return;
    try {
      const tx = db.transaction("thumbs", "readwrite");
      tx.objectStore("thumbs").put(dataUrl, key);
    } catch { /* Non-fatal cache write */ }
  }
  return { loadAll, put };
})();

function saveMediaMeta(file, width, height, duration = 0) {
  if (!width && !height && !duration) return;
  const key = ownKey(file);
  const existing = gallery.meta[key] || {};
  gallery.meta[key] = {
    width: width || existing.width || 0,
    height: height || existing.height || 0,
    duration: duration || existing.duration || 0,
    at: Date.now(),
  };
  gallery.meta = trimLocal(gallery.meta, 250);
  writeLocal("fd.cinema.meta", gallery.meta);
}

function captureThumbnail(file, media) {
  const width = media.videoWidth || media.naturalWidth;
  const height = media.videoHeight || media.naturalHeight;
  if (!width || !height) return false;
  saveMediaMeta(file, width, height, Number.isFinite(media.duration) ? media.duration : 0);
  const canvas = document.createElement("canvas");
  const maxW = 540;
  const maxH = 540;
  let cw = width;
  let ch = height;
  if (cw > maxW) { ch = Math.round(ch * maxW / cw); cw = maxW; }
  if (ch > maxH) { cw = Math.round(cw * maxH / ch); ch = maxH; }
  canvas.width = Math.max(1, cw);
  canvas.height = Math.max(1, ch);
  try {
    canvas.getContext("2d").drawImage(media, 0, 0, canvas.width, canvas.height);
    const dataUrl = canvas.toDataURL("image/jpeg", 0.8);
    if (gallery.thumbs.size >= 200) gallery.thumbs.delete(gallery.thumbs.keys().next().value);
    const key = ownKey(file);
    gallery.thumbs.set(key, dataUrl);
    void thumbDb.put(key, dataUrl);
    return true;
  } catch {
    return false;
  }
}

async function extractFromBlob(file, blob) {
  const [group] = category(file);
  const url = URL.createObjectURL(blob);
  try {
    if (group === "Photos") {
      await new Promise((resolve) => {
        const img = new Image();
        img.onload = () => { captureThumbnail(file, img); resolve(); };
        img.onerror = () => resolve();
        img.src = url;
      });
    } else if (group === "Videos") {
      await new Promise((resolve) => {
        const video = document.createElement("video");
        video.muted = true;
        video.playsInline = true;
        video.preload = "auto";
        let settled = false;
        const finish = () => {
          if (settled) return;
          settled = true;
          video.removeAttribute("src");
          video.load();
          resolve();
        };
        const timer = setTimeout(finish, 3500);
        video.addEventListener("loadeddata", () => {
          if (Number.isFinite(video.duration) && video.duration > 3) {
            video.currentTime = Math.min(video.duration * 0.12, 8);
          } else {
            captureThumbnail(file, video);
            clearTimeout(timer);
            finish();
          }
        }, { once: true });
        video.addEventListener("seeked", () => {
          captureThumbnail(file, video);
          clearTimeout(timer);
          finish();
        }, { once: true });
        video.addEventListener("error", () => { clearTimeout(timer); finish(); }, { once: true });
        video.src = url;
      });
    }
  } finally {
    URL.revokeObjectURL(url);
  }
}

async function probeCachedPreviews() {
  if (gallery.probingQueue || !window.__TAURI__) return;
  gallery.probingQueue = true;
  try {
    const candidates = gallery.files.filter((file) => {
      const [group] = category(file);
      return complete(file) && (group === "Videos" || group === "Photos") &&
        !gallery.thumbs.has(ownKey(file)) && !gallery.probedCache.has(ownKey(file));
    }).slice(0, 18);

    let updated = false;
    for (const file of candidates) {
      const key = ownKey(file);
      gallery.probedCache.add(key);
      try {
        const buf = await window.__TAURI__.core.invoke("cached_preview", { id: file.id });
        if (buf && buf.byteLength > 0) {
          await extractFromBlob(file, new Blob([buf]));
          if (gallery.thumbs.has(key)) updated = true;
        }
      } catch { /* Ignore missing or partial cache frames */ }
    }
    if (updated) renderLibrary();
  } finally {
    gallery.probingQueue = false;
  }
}

function updateLibrary(files, folders = []) {
  const present = new Set(files.filter(complete).map(ownKey));
  if (gallery.seen) {
    let changed = false;
    for (const key of present) if (!gallery.seen.has(key)) {
      gallery.recent[key] = { at: Date.now() };
      changed = true;
    }
    if (changed) {
      gallery.recent = trimLocal(gallery.recent, 160);
      writeLocal("fd.cinema.recent", gallery.recent);
    }
  }
  gallery.seen = present;
  const fingerprint = JSON.stringify([
    folders,
    files.map((file) => [file.id, file.folder, file.name, file.size, file.parts, file.uploaded, file.sync_state]),
  ]);
  if (gallery.fingerprint === fingerprint) return;
  gallery.fingerprint = fingerprint;
  gallery.files = files;
  gallery.vaultFolders = Array.isArray(folders) ? folders : [];
  renderLibrary();
  void probeCachedPreviews();
}

function recentFiles() {
  return gallery.files.filter((file) => complete(file) && gallery.recent[ownKey(file)])
    .sort((a, b) => gallery.recent[ownKey(b)].at - gallery.recent[ownKey(a)].at);
}

function resumeFiles() {
  return gallery.files.filter((file) => {
    const saved = gallery.playback[ownKey(file)];
    return category(file)[0] === "Videos" && complete(file) && saved && saved.time > 2 && !saved.finished;
  }).sort((a, b) => gallery.playback[ownKey(b)].at - gallery.playback[ownKey(a)].at);
}

function art(file, variant = "") {
  const [group, symbol] = category(file);
  const info = parseMediaInfo(file);
  const cover = make("div", "cover " + symbol + (variant ? " " + variant : ""));
  const thumb = gallery.thumbs.get(ownKey(file));
  if (thumb) {
    const image = make("img");
    image.src = thumb;
    image.alt = "";
    image.loading = "lazy";
    image.decoding = "async";
    cover.append(image);
  } else {
    const badge = make("span", "file-glyph");
    badge.append(icon(symbol));
    cover.append(badge, make("span", "cover-label", info.ext || group));
  }
  if (!variant.includes("hero-art")) {
    if (info.resBadge) cover.append(make("span", "cover-res", info.resBadge));
    if (info.duration > 0) cover.append(make("span", "cover-duration", formatClock(info.duration)));
  }
  return cover;
}

function card(file, resume = false) {
  const [group] = category(file);
  const info = parseMediaInfo(file);
  const cardEl = make("article", "media-card");
  cardEl.tabIndex = 0;
  cardEl.setAttribute("role", "button");
  cardEl.setAttribute("aria-label", (resume ? "Resume " : "Open ") + file.name);

  const artwork = art(file);
  const hoverOverlay = make("div", "card-hover-actions");
  const canPreview = complete(file) && (group === "Videos" || group === "Photos");
  if (canPreview) {
    const playBtn = action(resume ? "Resume" : (group === "Videos" ? "Play" : "View"), "play", (e) => {
      e.stopPropagation();
      choosePreview(file);
    }, "card-mini-btn play-pill");
    hoverOverlay.append(playBtn);
  }
  if (isSynced(file) && model?.snapshot?.online && model?.snapshot?.channel) {
    const dlBtn = action("", "download", (e) => {
      e.stopPropagation();
      void download(file);
    }, "card-mini-btn");
    dlBtn.title = "Save copy";
    dlBtn.setAttribute("aria-label", "Save copy of " + file.name);
    hoverOverlay.append(dlBtn);
  }
  const infoBtn = action("", "info", (e) => {
    e.stopPropagation();
    showDetails(file);
  }, "card-mini-btn");
  infoBtn.title = "Details & folder";
  infoBtn.setAttribute("aria-label", "Details for " + file.name);
  hoverOverlay.append(infoBtn);
  artwork.append(hoverOverlay);

  if (resume) {
    const meter = make("progress", "watch-progress");
    const saved = gallery.playback[ownKey(file)];
    meter.max = saved.duration || 1;
    meter.value = saved.time;
    meter.setAttribute("aria-label", "Playback progress");
    artwork.append(meter);
  }

  const body = make("div", "card-body-meta");
  const title = make("strong", "media-title", info.title);
  title.title = file.name;
  const folder = fileFolder(file);
  const metaParts = [isSynced(file) ? size(file.size) : `${size(file.size)} · ${syncLabel(file)}`];
  if (info.year) metaParts.unshift(info.year);
  if (info.episode) metaParts.unshift(info.episode);
  if (folder) metaParts.push(folder);
  else if (info.ext) metaParts.push(info.ext);
  const sub = make("span", "media-meta", metaParts.join(" · "));

  body.append(title, sub);
  cardEl.append(artwork, body);
  cardEl.addEventListener("click", () => (resume ? choosePreview(file) : showDetails(file)));
  cardEl.addEventListener("keydown", (e) => {
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      resume ? choosePreview(file) : showDetails(file);
    }
  });
  return cardEl;
}

function openCategory(group) {
  el("vault-search").value = "";
  gallery.category = group;
  gallery.folderFilter = "ALL";
  gallery.limit = 72;
  navigate("library");
}

function shelf(title, files, option = {}) {
  const section = make("section", "shelf");
  const header = make("header", "shelf-header");
  const titleWrap = make("div", "shelf-title-wrap");
  titleWrap.append(make("h2", "", title));
  if (files.length) titleWrap.append(make("span", "shelf-count", String(files.length)));
  header.append(titleWrap);
  if (files.length && option.category) {
    header.append(action("Browse all", "arrow", () => openCategory(option.category)));
  }
  section.append(header);
  if (!files.length) {
    section.append(make("p", "shelf-empty", option.empty || "No " + title.toLowerCase() + " in your vault yet."));
    return section;
  }

  const viewport = make("div", "shelf-viewport");
  const row = make("div", "shelf-row");
  row.tabIndex = 0;
  row.setAttribute("aria-label", title);
  row.append(...files.slice(0, 18).map((file) => card(file, option.resume)));

  const prevBtn = action("", "chevronLeft", () => {
    row.scrollBy({ left: -Math.max(320, row.clientWidth * 0.78), behavior: "smooth" });
  }, "shelf-arrow prev");
  prevBtn.setAttribute("aria-label", "Scroll " + title + " left");
  const nextBtn = action("", "chevronRight", () => {
    row.scrollBy({ left: Math.max(320, row.clientWidth * 0.78), behavior: "smooth" });
  }, "shelf-arrow next");
  nextBtn.setAttribute("aria-label", "Scroll " + title + " right");

  viewport.append(prevBtn, row, nextBtn);
  section.append(viewport);
  return section;
}

function drawHome() {
  const finished = gallery.files.filter(complete);
  const recent = recentFiles();
  const resume = resumeFiles();
  const videos = finished.filter((file) => category(file)[0] === "Videos");
  const photos = finished.filter((file) => category(file)[0] === "Photos");

  // Pick strongest featured item: active resume -> video with real thumb -> latest video -> photo with thumb -> any file
  const featured =
    resume[0] ||
    videos.find((f) => gallery.thumbs.has(ownKey(f))) ||
    recent.find((f) => category(f)[0] === "Videos") ||
    videos[0] ||
    photos.find((f) => gallery.thumbs.has(ownKey(f))) ||
    photos[0] ||
    finished[0] ||
    null;

  const feature = el("featured");
  const side = el("feature-aside");
  feature.replaceChildren();
  side.replaceChildren();

  const totalBytes = gallery.files.reduce((acc, f) => acc + f.size, 0);
  el("home-count").textContent = gallery.files.length
    ? `${gallery.files.length} ${gallery.files.length === 1 ? "file" : "files"} · ${size(totalBytes)}`
    : "";

  const ambient = make("div", "feature-ambient");
  ambient.setAttribute("aria-hidden", "true");
  ambient.append(make("div", "aperture"), make("div", "aperture aperture-inner"));
  feature.append(ambient);

  const copy = make("div", "feature-copy");
  if (featured) {
    const [group] = category(featured);
    const info = parseMediaInfo(featured);
    feature.append(art(featured, "hero-art"));
    const isResume = resume.includes(featured);
    copy.append(
      make("p", "label", isResume ? "CONTINUE WATCHING" : (recent.includes(featured) ? "RECENTLY ADDED" : `FEATURED ${group.slice(0, -1).toUpperCase()}`)),
      make("h2", "", info.title)
    );
    const metaRow = make("div", "feature-meta-row");
    metaRow.append(make("span", "meta-match", syncLabel(featured)));
    if (info.year) metaRow.append(make("span", "meta-chip", info.year));
    if (info.resBadge) metaRow.append(make("span", "meta-chip", info.resBadge));
    if (info.ext) metaRow.append(make("span", "meta-chip", info.ext));
    if (info.duration > 0) metaRow.append(make("span", "meta-chip", formatClock(info.duration)));
    metaRow.append(make("span", "meta-chip", size(featured.size)));
    copy.append(metaRow);

    const saved = gallery.playback[ownKey(featured)];
    const subline = isResume && saved
      ? `Resume at ${formatClock(saved.time)} · ${featured.name}`
      : `${featured.name} · ${featured.parts} encrypted ${featured.parts === 1 ? "chunk" : "chunks"}`;
    copy.append(make("p", "feature-meta", subline));

    const controls = make("div", "hero-actions");
    if (group === "Videos" || group === "Photos") {
      controls.append(action(isResume ? "Resume" : (group === "Videos" ? "Play" : "View"), "play", () => choosePreview(featured), "cinema-white"));
    }
    controls.append(action("More Info", "info", () => showDetails(featured)));
    if (isSynced(featured) && model.snapshot?.online && model.snapshot?.channel) {
      controls.append(action("Save copy", "download", () => void download(featured), "ghost-btn"));
    }
    copy.append(controls);
  } else {
    copy.append(
      make("p", "label", "PERSONAL CINEMA VAULT"),
      make("h2", "", "Private encrypted media, ready to stream"),
      make("p", "feature-meta", "Connect your Telegram storage channel, drop files to encrypt into 4 MiB chunks, or mount your Explorer drive.")
    );
    const controls = make("div", "hero-actions");
    const connected = model.snapshot?.online && model.snapshot?.channel;
    controls.append(
      connected
        ? action("Upload files", "upload", upload, "primary")
        : action("Connect Telegram", "send", () => navigate("connection"), "primary"),
      action("Open File Manager", "library", () => openCategory("All"))
    );
    copy.append(controls);
  }
  feature.append(copy);

  // Right 2 tall spotlight cards (next 2 media items, or category cards if library has < 2 files)
  const pool = [...resume, ...recent, ...videos, ...photos, ...finished]
    .filter((f, idx, arr) => f !== featured && arr.findIndex((x) => ownKey(x) === ownKey(f)) === idx);
  const spotlights = pool.slice(0, 2);

  if (spotlights.length > 0) {
    for (const item of spotlights) {
      const [group] = category(item);
      const info = parseMediaInfo(item);
      const tile = make("button", "spotlight-card");
      tile.type = "button";
      tile.append(art(item));
      const body = make("div", "spotlight-body");
      body.append(
        make("span", "spotlight-eyebrow", group === "Videos" ? "Cinema" : group),
        make("strong", "spotlight-title", info.title),
        make("span", "spotlight-sub", [info.resBadge || info.ext, size(item.size)].filter(Boolean).join(" · "))
      );
      tile.append(body);
      tile.addEventListener("click", () => (group === "Videos" || group === "Photos") ? choosePreview(item) : showDetails(item));
      side.append(tile);
    }
  }
  while (side.children.length < 2) {
    const isFirst = side.children.length === 0;
    const group = isFirst ? "Videos" : "Photos";
    const count = gallery.files.filter((f) => category(f)[0] === group).length;
    const tile = make("button", "spotlight-card");
    tile.type = "button";
    const cover = make("div", "cover " + (isFirst ? "video" : "photo"));
    const glyph = make("span", "file-glyph");
    glyph.append(icon(isFirst ? "video" : "photo"));
    cover.append(glyph);
    tile.append(cover);
    const body = make("div", "spotlight-body");
    body.append(
      make("span", "spotlight-eyebrow", "COLLECTION"),
      make("strong", "spotlight-title", group),
      make("span", "spotlight-sub", `${count} ${count === 1 ? "item" : "items"}`)
    );
    tile.append(body);
    tile.addEventListener("click", () => openCategory(group));
    side.append(tile);
  }

  const shelves = el("shelves");
  const rows = [
    shelf("Continue Watching", resume, { resume: true, empty: "Videos you play from your vault will appear here with resume progress." }),
    shelf("Recently Added", recent, { empty: "Completed uploads observed in this vault will appear here." }),
    shelf("Videos", [...videos].sort((a, b) => a.name.localeCompare(b.name)), { category: "Videos" }),
    shelf("Photos", [...photos].sort((a, b) => a.name.localeCompare(b.name)), { category: "Photos" }),
    shelf("Documents", finished.filter((f) => category(f)[0] === "Documents").sort((a, b) => a.name.localeCompare(b.name)), { category: "Documents" }),
    shelf("Projects & Archives", finished.filter((f) => category(f)[0] === "Projects").sort((a, b) => a.name.localeCompare(b.name)), { category: "Projects" }),
  ];
  shelves.replaceChildren(...rows);
}

function drawFolderBar() {
  const bar = el("folder-bar");
  const counts = new Map();
  let unfiled = 0;
  for (const file of gallery.files) {
    const f = fileFolder(file);
    if (f) counts.set(f, (counts.get(f) || 0) + 1);
    else unfiled++;
  }
  const chips = [
    { key: "ALL", label: `All folders (${gallery.files.length})` },
    { key: "UNFILED", label: `Root (${unfiled})` },
    ...gallery.vaultFolders.map((name) => ({ key: name, label: `${name} (${counts.get(name) || 0})` })),
  ];
  bar.replaceChildren(...chips.map((item) => {
    const btn = make("button", "folder-chip" + (gallery.folderFilter === item.key ? " active" : ""), item.label);
    btn.type = "button";
    btn.addEventListener("click", () => {
      gallery.folderFilter = item.key;
      gallery.limit = 72;
      drawFiles();
    });
    return btn;
  }));
}

function buildListRow(file) {
  const [group] = category(file);
  const info = parseMediaInfo(file);
  const row = make("div", "list-row");
  const thumb = art(file);
  const nameCol = make("div", "list-row-name");
  const title = make("strong", "", info.title);
  title.title = file.name;
  const sub = make("small", "", file.name);
  nameCol.append(title, sub);

  const folderCol = make("div", "list-cell");
  const folder = fileFolder(file);
  folderCol.append(make("span", "list-folder-tag", folder || group));

  const sizeCol = make("div", "list-cell", size(file.size));
  const chunkCol = make("div", "list-cell list-cell-chunks", isSynced(file) ? `${file.uploaded}/${file.parts} chunks` : syncLabel(file));

  const actions = make("div", "list-actions");
  if (complete(file) && (group === "Videos" || group === "Photos")) {
    actions.append(action(group === "Videos" ? "Play" : "View", "play", () => choosePreview(file), "primary"));
  }
  if (isSynced(file) && model?.snapshot?.online && model?.snapshot?.channel) {
    actions.append(action("Save", "download", () => void download(file)));
  }
  actions.append(action("Info", "info", () => showDetails(file)));

  row.append(thumb, nameCol, folderCol, sizeCol, chunkCol, actions);
  return row;
}

function drawFiles() {
  const query = el("vault-search").value.trim().toLocaleLowerCase();
  let records = gallery.files.filter((file) => {
    if (gallery.category === "Recent") {
      if (!complete(file) || !gallery.recent[ownKey(file)]) return false;
    } else if (gallery.category !== "All" && category(file)[0] !== gallery.category) {
      return false;
    }
    const f = fileFolder(file);
    if (gallery.folderFilter === "UNFILED" && f !== "") return false;
    if (gallery.folderFilter !== "ALL" && gallery.folderFilter !== "UNFILED" && f !== gallery.folderFilter) return false;
    if (query && !file.name.toLocaleLowerCase().includes(query) && !f.toLocaleLowerCase().includes(query)) return false;
    return true;
  });

  const sortMode = gallery.sort;
  records.sort((a, b) => {
    if (sortMode === "size-desc") return b.size - a.size;
    if (sortMode === "size-asc") return a.size - b.size;
    if (sortMode === "type") return category(a)[0].localeCompare(category(b)[0]) || a.name.localeCompare(b.name);
    if (sortMode === "recent") return (gallery.recent[ownKey(b)]?.at || 0) - (gallery.recent[ownKey(a)]?.at || 0) || a.name.localeCompare(b.name);
    return a.name.localeCompare(b.name);
  });

  const heading = query
    ? `Search: "${el("vault-search").value.trim()}"`
    : gallery.folderFilter !== "ALL"
      ? (gallery.folderFilter === "UNFILED" ? "Unfiled files" : `Folder: ${gallery.folderFilter}`)
      : gallery.category === "Recent" ? "Recently Added" : gallery.category === "All" ? "File Manager" : gallery.category;
  el("library-heading").textContent = heading;

  const totalSize = records.reduce((sum, f) => sum + f.size, 0);
  el("file-count").textContent = `${records.length} ${records.length === 1 ? "file" : "files"} · ${size(totalSize)}`;
  el("grid-view").setAttribute("aria-pressed", String(gallery.layout === "grid"));
  el("list-view").setAttribute("aria-pressed", String(gallery.layout === "list"));

  drawFolderBar();

  const list = el("library-grid");
  list.classList.toggle("list-mode", gallery.layout === "list");
  const slice = records.slice(0, gallery.limit);
  list.replaceChildren(...slice.map((file) => (gallery.layout === "list" ? buildListRow(file) : card(file))));

  const more = el("library-more");
  more.hidden = records.length <= gallery.limit;
  more.textContent = `Show more files (${slice.length} of ${records.length})`;

  const empty = el("library-empty");
  empty.textContent = query ? "No files match your search." : "No files in this view yet.";
  empty.hidden = records.length > 0;

  const filters = el("category-filters");
  for (const button of filters.children) {
    button.setAttribute("aria-pressed", String(button.dataset.category === gallery.category));
  }
}

function renderLibrary() {
  if (gallery.page === "vault") drawHome();
  if (gallery.page === "library") drawFiles();
}

function showDetails(file) {
  gallery.selected = file;
  const info = parseMediaInfo(file);
  el("details-title").textContent = file.name;
  el("details-art").replaceChildren(art(file, "detail-art"));

  const tags = [];
  const [group] = category(file);
  tags.push(group);
  if (info.ext) tags.push(info.ext);
  if (info.resBadge) tags.push(info.resBadge);
  if (info.duration > 0) tags.push(formatClock(info.duration));
  el("details-tags").replaceChildren(...tags.map((t) => make("span", "meta-chip", t)));

  const fields = [
    ["Size", size(file.size) + ` (${file.size.toLocaleString()} bytes)`],
    ["Chunks", `${file.uploaded} / ${file.parts} encrypted`],
    ["Status", syncLabel(file)],
  ];
  if (info.width && info.height) fields.push(["Dimensions", `${info.width} × ${info.height}`]);
  const added = gallery.recent[ownKey(file)];
  if (added) fields.push(["Observed", new Date(added.at).toLocaleDateString()]);
  el("details-data").replaceChildren(...fields.flatMap(([key, value]) => [make("dt", "", key), make("dd", "", value)]));

  const folderSelect = el("details-folder");
  folderSelect.replaceChildren(
    new Option("Root (/)", ""),
    ...gallery.vaultFolders.map((name) => new Option(name, name))
  );
  folderSelect.value = fileFolder(file);
  el("details-rename-input").value = file.name;

  const preview = complete(file) && (group === "Videos" || group === "Photos");
  el("details-preview").hidden = !preview;
  el("details-note").textContent = preview
    ? (gallery.local.has(ownKey(file))
      ? "Local media file is linked and ready for instant playback."
      : "Choose a local copy for instant playback and thumbnail capture, or save a decrypted copy from your vault.")
    : "";
  el("details-download").textContent = isSynced(file) ? "Save copy" : "Syncing…";
  el("details-download").prepend(icon(isSynced(file) ? "download" : "upload"));
  el("details-download").disabled = !(isSynced(file) && model.snapshot?.online && model.snapshot?.channel);
  el("details-modal").showModal();
}

function choosePreview(file) {
  const cached = gallery.local.get(ownKey(file));
  if (cached) { openViewer(file, cached); return; }
  gallery.requested = file;
  const input = el("preview-input");
  input.accept = category(file)[0] === "Videos" ? "video/*,.mkv,.avi,.mov,.m4v" : "image/*,.heic,.tiff";
  input.value = "";
  input.click();
}

function remember(file, video) {
  if (!Number.isFinite(video.duration) || !Number.isFinite(video.currentTime) || video.currentTime < 2) return;
  gallery.playback[ownKey(file)] = {
    time: video.currentTime,
    duration: video.duration,
    at: Date.now(),
    finished: video.ended || video.currentTime >= Math.max(video.duration * 0.97, video.duration - 8),
  };
  gallery.playback = trimLocal(gallery.playback, 100);
  writeLocal("fd.cinema.playback", gallery.playback);
}

/* Custom Cinema Video & Photo Player */
function mediaSiblings(file) {
  const group = category(file)[0];
  return gallery.files.filter((f) => complete(f) && category(f)[0] === group)
    .sort((a, b) => a.name.localeCompare(b.name));
}

function stepSibling(delta) {
  if (!gallery.active) return;
  const list = mediaSiblings(gallery.active.file);
  if (list.length < 2) return;
  const idx = list.findIndex((f) => ownKey(f) === ownKey(gallery.active.file));
  const next = list[(idx + delta + list.length) % list.length];
  if (!next) return;
  if (gallery.local.has(ownKey(next))) {
    const wasMinimized = gallery.minimized;
    destroyActiveMedia();
    openViewer(next, gallery.local.get(ownKey(next)), wasMinimized);
  } else {
    feedback(`Link local copy of "${next.name}" to play next.`, false);
    if (gallery.minimized) expandViewer();
    choosePreview(next);
  }
}

function syncPlayerUI() {
  const active = gallery.active;
  if (!active || active.isPhoto) return;
  const v = active.media;
  const playing = !v.paused && !v.ended;
  el("player-play").replaceChildren(icon(playing ? "pause" : "play"));
  el("mini-play").replaceChildren(icon(playing ? "pause" : "play"));
  el("player-mute").replaceChildren(icon(v.muted || v.volume === 0 ? "mute" : "volume"));
  el("mini-mute").replaceChildren(icon(v.muted || v.volume === 0 ? "mute" : "volume"));
  el("player-volume").value = v.muted ? "0" : String(v.volume);

  const dur = Number.isFinite(v.duration) && v.duration > 0 ? v.duration : 0;
  const cur = Number.isFinite(v.currentTime) ? v.currentTime : 0;
  const ratio = dur ? Math.round((cur / dur) * 1000) : 0;
  el("player-seek").value = String(ratio);
  el("mini-seek").value = String(ratio);
  const timeText = `${formatClock(cur)} / ${formatClock(dur)}`;
  el("player-time").textContent = timeText;
  el("mini-time").textContent = timeText;

  if (dur && v.buffered.length > 0) {
    const end = v.buffered.end(v.buffered.length - 1);
    el("player-buffer").style.width = `${Math.min(100, (end / dur) * 100)}%`;
  } else {
    el("player-buffer").style.width = "0%";
  }
}

function resetViewerIdle() {
  const modal = el("viewer");
  modal.classList.remove("controls-idle");
  clearTimeout(gallery.idleTimer);
  if (gallery.active && !gallery.active.isPhoto && !gallery.active.media.paused && modal.open) {
    gallery.idleTimer = setTimeout(() => modal.classList.add("controls-idle"), 2600);
  }
}

function destroyActiveMedia() {
  const active = gallery.active;
  if (!active) return;
  clearTimeout(gallery.idleTimer);
  if (!active.isPhoto) {
    remember(active.file, active.media);
    active.media.pause();
    active.media.removeAttribute("src");
    active.media.load();
  }
  active.media.remove();
  URL.revokeObjectURL(active.url);
  gallery.active = null;
  gallery.minimized = false;
  el("mini-player").hidden = true;
  document.body.classList.remove("has-mini-player");
  el("viewer-stage").replaceChildren();
  el("viewer-stage").classList.remove("photo-zoomed");
}

function minimizeViewer() {
  const active = gallery.active;
  if (!active || active.isPhoto) return;
  let host = el("hidden-media-host");
  if (!host) {
    host = make("div");
    host.id = "hidden-media-host";
    host.style.cssText = "position:fixed;width:1px;height:1px;opacity:0;pointer-events:none;overflow:hidden;bottom:0;left:0;";
    document.body.append(host);
  }
  host.append(active.media);
  gallery.minimized = true;
  if (el("viewer").open) el("viewer").close();
  if (document.fullscreenElement) void document.exitFullscreen().catch(() => {});

  const info = parseMediaInfo(active.file);
  el("mini-title").textContent = info.title;
  el("mini-sub").textContent = [info.resBadge || info.ext, size(active.file.size)].filter(Boolean).join(" · ");
  const thumbWrap = el("mini-thumb");
  const thumbUrl = gallery.thumbs.get(ownKey(active.file));
  if (thumbUrl) {
    const img = make("img");
    img.src = thumbUrl;
    img.alt = "";
    thumbWrap.replaceChildren(img);
  } else {
    thumbWrap.replaceChildren(icon("video"));
  }
  el("mini-player").hidden = false;
  document.body.classList.add("has-mini-player");
  syncPlayerUI();
}

function expandViewer() {
  const active = gallery.active;
  if (!active) return;
  gallery.minimized = false;
  el("mini-player").hidden = true;
  document.body.classList.remove("has-mini-player");
  el("viewer-stage").replaceChildren(active.media);
  if (!el("viewer").open) el("viewer").showModal();
  syncPlayerUI();
  resetViewerIdle();
}

function openViewer(file, local, startMinimized = false) {
  if (gallery.active) destroyActiveMedia();
  if (el("details-modal").open) el("details-modal").close();

  const isVideo = category(file)[0] === "Videos";
  const info = parseMediaInfo(file);
  const media = make(isVideo ? "video" : "img", "viewer-media");
  const url = URL.createObjectURL(local);
  gallery.active = { file, media, url, isPhoto: !isVideo };

  el("viewer-title").textContent = info.title;
  const badges = [info.resBadge, info.ext, size(file.size)].filter(Boolean);
  el("viewer-badges").replaceChildren(...badges.map((b) => make("span", "meta-chip", b)));
  el("player-controls").hidden = !isVideo;
  el("photo-controls").hidden = isVideo;
  el("viewer-minimize").hidden = !isVideo;

  const stage = el("viewer-stage");
  stage.classList.remove("photo-zoomed");
  stage.replaceChildren(media);

  if (isVideo) {
    media.controls = false;
    media.preload = "metadata";
    media.playbackRate = Number(el("player-speed").value) || 1;

    media.addEventListener("loadedmetadata", () => {
      const saved = gallery.playback[ownKey(file)];
      if (saved && !saved.finished && Number.isFinite(media.duration)) {
        media.currentTime = Math.min(saved.time, Math.max(0, media.duration - 1));
      }
      saveMediaMeta(file, media.videoWidth, media.videoHeight, media.duration);
      syncPlayerUI();
    });
    media.addEventListener("loadeddata", () => {
      if (captureThumbnail(file, media)) renderLibrary();
      syncPlayerUI();
    }, { once: true });
    media.addEventListener("play", () => { syncPlayerUI(); resetViewerIdle(); });
    media.addEventListener("pause", () => { remember(file, media); syncPlayerUI(); resetViewerIdle(); });
    media.addEventListener("volumechange", syncPlayerUI);
    media.addEventListener("progress", syncPlayerUI);
    media.addEventListener("ended", () => { remember(file, media); syncPlayerUI(); resetViewerIdle(); });
    let written = 0;
    media.addEventListener("timeupdate", () => {
      syncPlayerUI();
      if (Math.abs(media.currentTime - written) >= 5) {
        remember(file, media);
        written = media.currentTime;
        if (!gallery.thumbs.has(ownKey(file))) captureThumbnail(file, media);
      }
    });
    media.addEventListener("click", () => {
      if (media.paused) void media.play().catch(() => {}); else media.pause();
    });
    media.addEventListener("dblclick", () => el("viewer-fullscreen").click());
    media.src = url;
    void media.play().catch(() => {});
  } else {
    media.alt = file.name;
    media.addEventListener("load", () => {
      if (captureThumbnail(file, media)) renderLibrary();
    }, { once: true });
    media.addEventListener("click", () => el("photo-zoom").click());
    media.src = url;
  }

  media.addEventListener("error", () => {
    stage.replaceChildren(make("p", "empty-panel", "This local file could not be decoded by the media viewer."));
  });

  if (startMinimized && isVideo) {
    minimizeViewer();
  } else {
    el("viewer").showModal();
    syncPlayerUI();
    resetViewerIdle();
  }
}

function openFolderDialog() {
  renderFolderManageList();
  el("folder-dialog").showModal();
  el("folder-name-input").focus();
}

function renderFolderManageList() {
  const list = el("folder-manage-list");
  if (!gallery.vaultFolders.length) {
    list.replaceChildren(make("p", "subtle", "No folders yet. Create one above — it immediately appears in your virtual drive."));
    return;
  }
  list.replaceChildren(...gallery.vaultFolders.map((name) => {
    const item = make("div", "folder-manage-item");
    const count = gallery.files.filter((f) => fileFolder(f) === name).length;
    const label = make("span", "", `${name} · ${count} ${count === 1 ? "file" : "files"}`);
    const btns = make("div", "inline");
    btns.append(
      action("Open", "", () => {
        el("folder-dialog").close();
        gallery.category = "All";
        gallery.folderFilter = name;
        navigate("library");
      }),
      action("Delete", "", async () => {
        try {
          await window.__TAURI__.core.invoke("delete_path", { path: name });
          if (gallery.folderFilter === name) gallery.folderFilter = "ALL";
          await refresh();
          renderFolderManageList();
          feedback(`Deleted folder "${name}".`);
        } catch (err) {
          feedback(String(err), true);
        }
      })
    );
    item.append(label, btns);
    return item;
  }));
}

function initLibrary() {
  for (const node of document.querySelectorAll("[data-icon]")) node.prepend(icon(node.dataset.icon));

  // Populate custom player button icons
  el("player-play").append(icon("play"));
  el("player-back").append(icon("back10"));
  el("player-fwd").append(icon("fwd10"));
  el("player-prev").append(icon("prev"));
  el("player-next").append(icon("next"));
  el("player-mute").append(icon("volume"));
  el("player-pip").append(icon("pip"));
  el("mini-prev").append(icon("prev"));
  el("mini-play").append(icon("play"));
  el("mini-next").append(icon("next"));
  el("mini-mute").append(icon("volume"));
  el("mini-expand").append(icon("expand"));
  el("mini-close").append(icon("close"));

  void thumbDb.loadAll().then(() => renderLibrary());

  el("drop-zone").addEventListener("click", upload);
  el("transfer-float").addEventListener("click", () => navigate("transfers"));

  for (const group of ["All", "Videos", "Photos", "Documents", "Projects", "Recent"]) {
    const button = make("button", "", group === "Recent" ? "Recently Added" : group);
    button.type = "button";
    button.dataset.category = group;
    button.addEventListener("click", () => {
      gallery.category = group;
      gallery.limit = 72;
      drawFiles();
    });
    el("category-filters").append(button);
  }

  el("library-sort").addEventListener("change", (e) => {
    gallery.sort = e.target.value;
    drawFiles();
  });
  el("library-more").addEventListener("click", () => { gallery.limit += 72; drawFiles(); });
  el("grid-view").addEventListener("click", () => { gallery.layout = "grid"; drawFiles(); });
  el("list-view").addEventListener("click", () => { gallery.layout = "list"; drawFiles(); });

  el("vault-search").addEventListener("input", () => {
    gallery.limit = 72;
    if (gallery.page !== "library") {
      gallery.category = "All";
      gallery.folderFilter = "ALL";
      navigate("library");
    } else {
      drawFiles();
    }
  });

  // Folder controls
  el("nav-folders-btn").addEventListener("click", openFolderDialog);
  el("new-folder-top").addEventListener("click", openFolderDialog);
  el("new-folder-lib").addEventListener("click", openFolderDialog);
  el("folder-create-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    const name = el("folder-name-input").value.trim();
    if (!name) return;
    try {
      await window.__TAURI__.core.invoke("create_folder", { folder: name });
      el("folder-name-input").value = "";
      await refresh();
      renderFolderManageList();
      feedback(`Folder "${name}" created.`);
    } catch (err) {
      feedback(String(err), true);
    }
  });

  el("details-folder").addEventListener("change", async (e) => {
    if (!gallery.selected) return;
    const file = gallery.selected;
    const targetFolder = e.target.value;
    const dst = targetFolder ? `${targetFolder}/${file.name}` : file.name;
    try {
      await window.__TAURI__.core.invoke("rename_path", { src: relPath(file), dst });
      await refresh();
      const updated = gallery.files.find((f) => f.id === file.id);
      if (updated) gallery.selected = updated;
      feedback(`Moved "${file.name}"${targetFolder ? ` to ${targetFolder}` : " to root"}.`);
    } catch (err) {
      e.target.value = fileFolder(file);
      feedback(String(err), true);
    }
  });

  el("details-rename-btn").addEventListener("click", async () => {
    const file = gallery.selected;
    if (!file) return;
    const nextName = el("details-rename-input").value.trim();
    if (!nextName || nextName === file.name) return;
    const dst = file.folder ? `${file.folder}/${nextName}` : nextName;
    try {
      await window.__TAURI__.core.invoke("rename_path", { src: relPath(file), dst });
      el("details-modal").close();
      await refresh();
      feedback(`Renamed to "${nextName}".`);
    } catch (err) {
      feedback(String(err), true);
    }
  });

  el("details-delete").addEventListener("click", async () => {
    const file = gallery.selected;
    if (!file) return;
    try {
      await window.__TAURI__.core.invoke("delete_path", { path: relPath(file) });
      el("details-modal").close();
      await refresh();
      feedback(`Deleted "${file.name}".`);
    } catch (err) {
      feedback(String(err), true);
    }
  });

  // Local media folder scan for real thumbnails & instant playback
  const triggerScan = () => {
    el("folder-scan-input").value = "";
    el("folder-scan-input").click();
  };
  el("scan-media").addEventListener("click", triggerScan);
  el("scan-media-lib").addEventListener("click", triggerScan);
  el("folder-scan-input").addEventListener("change", async (e) => {
    const picked = Array.from(e.target.files || []);
    if (!picked.length) return;
    const lookup = new Map();
    for (const f of picked) lookup.set(`${f.name.toLocaleLowerCase()}:${f.size}`, f);
    const matches = [];
    for (const vf of gallery.files) {
      const m = lookup.get(`${vf.name.toLocaleLowerCase()}:${vf.size}`);
      if (m) {
        if (gallery.local.size >= 48) gallery.local.delete(gallery.local.keys().next().value);
        gallery.local.set(ownKey(vf), m);
        matches.push([vf, m]);
      }
    }
    if (!matches.length) {
      feedback("No matching vault files were found in the selected folder.");
      return;
    }
    feedback(`Linked ${matches.length} local ${matches.length === 1 ? "file" : "files"}. Generating thumbnails…`, false, true);
    let generated = 0;
    for (const [vf, localFile] of matches.slice(0, 60)) {
      const [group] = category(vf);
      if ((group === "Videos" || group === "Photos") && !gallery.thumbs.has(ownKey(vf))) {
        await extractFromBlob(vf, localFile);
        if (gallery.thumbs.has(ownKey(vf))) generated++;
      }
    }
    renderLibrary();
    feedback(`Linked ${matches.length} local ${matches.length === 1 ? "file" : "files"}${generated ? ` · ${generated} thumbnails captured` : ""}.`);
  });

  el("details-preview").addEventListener("click", () => {
    const file = gallery.selected;
    if (!file) return;
    el("details-modal").close();
    choosePreview(file);
  });
  el("details-download").addEventListener("click", () => {
    const file = gallery.selected;
    if (!file) return;
    el("details-modal").close();
    if (complete(file)) void download(file); else void upload();
  });

  el("preview-input").addEventListener("change", (event) => {
    const file = gallery.requested;
    const local = event.target.files[0];
    gallery.requested = null;
    if (!file || !local) return;
    if (local.name.toLocaleLowerCase() !== file.name.toLocaleLowerCase() || local.size !== file.size) {
      feedback("Select a local copy with the same filename and size as " + file.name + ".", true);
      return;
    }
    if (gallery.local.size >= 48) gallery.local.delete(gallery.local.keys().next().value);
    gallery.local.set(ownKey(file), local);
    openViewer(file, local);
  });

  // Cinema Player Controls
  const togglePlay = () => {
    const active = gallery.active;
    if (!active || active.isPhoto) return;
    if (active.media.paused) void active.media.play().catch(() => {});
    else active.media.pause();
  };
  el("player-play").addEventListener("click", togglePlay);
  el("mini-play").addEventListener("click", togglePlay);
  el("player-back").addEventListener("click", () => {
    if (gallery.active && !gallery.active.isPhoto) gallery.active.media.currentTime = Math.max(0, gallery.active.media.currentTime - 10);
  });
  el("player-fwd").addEventListener("click", () => {
    if (gallery.active && !gallery.active.isPhoto && Number.isFinite(gallery.active.media.duration)) {
      gallery.active.media.currentTime = Math.min(gallery.active.media.duration, gallery.active.media.currentTime + 10);
    }
  });
  el("player-prev").addEventListener("click", () => stepSibling(-1));
  el("player-next").addEventListener("click", () => stepSibling(1));
  el("mini-prev").addEventListener("click", () => stepSibling(-1));
  el("mini-next").addEventListener("click", () => stepSibling(1));

  const toggleMute = () => {
    if (!gallery.active || gallery.active.isPhoto) return;
    gallery.active.media.muted = !gallery.active.media.muted;
  };
  el("player-mute").addEventListener("click", toggleMute);
  el("mini-mute").addEventListener("click", toggleMute);
  el("player-volume").addEventListener("input", (e) => {
    if (!gallery.active || gallery.active.isPhoto) return;
    const val = Number(e.target.value);
    gallery.active.media.volume = val;
    gallery.active.media.muted = val === 0;
  });

  const seekFromInput = (input) => {
    if (!gallery.active || gallery.active.isPhoto || !Number.isFinite(gallery.active.media.duration)) return;
    gallery.active.media.currentTime = (Number(input.value) / 1000) * gallery.active.media.duration;
  };
  el("player-seek").addEventListener("input", () => seekFromInput(el("player-seek")));
  el("mini-seek").addEventListener("input", () => seekFromInput(el("mini-seek")));

  el("player-progress-wrap").addEventListener("mousemove", (e) => {
    const active = gallery.active;
    if (!active || active.isPhoto || !Number.isFinite(active.media.duration) || !active.media.duration) return;
    const rect = e.currentTarget.getBoundingClientRect();
    const frac = Math.min(1, Math.max(0, (e.clientX - rect.left) / rect.width));
    const tip = el("player-seek-tip");
    tip.hidden = false;
    tip.style.left = `${frac * 100}%`;
    tip.textContent = formatClock(frac * active.media.duration);
  });
  el("player-progress-wrap").addEventListener("mouseleave", () => { el("player-seek-tip").hidden = true; });

  el("player-speed").addEventListener("change", (e) => {
    if (gallery.active && !gallery.active.isPhoto) gallery.active.media.playbackRate = Number(e.target.value) || 1;
  });
  el("player-pip").addEventListener("click", async () => {
    const active = gallery.active;
    if (!active || active.isPhoto || !document.pictureInPictureEnabled) return;
    try {
      if (document.pictureInPictureElement) await document.exitPictureInPicture();
      else await active.media.requestPictureInPicture();
    } catch { /* PiP unavailable */ }
  });

  el("viewer-download").addEventListener("click", () => {
    if (gallery.active) void download(gallery.active.file);
  });
  el("viewer-minimize").addEventListener("click", minimizeViewer);
  el("mini-expand").addEventListener("click", expandViewer);
  el("mini-close").addEventListener("click", () => {
    destroyActiveMedia();
    renderLibrary();
  });

  el("viewer-fullscreen").addEventListener("click", async () => {
    try {
      if (document.fullscreenElement) await document.exitFullscreen();
      else await el("viewer").requestFullscreen();
    } catch { /* The viewer already fills the application window. */ }
  });
  el("viewer-close").addEventListener("click", () => el("viewer").close());
  el("viewer").addEventListener("mousemove", resetViewerIdle);
  el("viewer").addEventListener("close", () => {
    if (gallery.minimized) return;
    destroyActiveMedia();
    if (document.fullscreenElement) void document.exitFullscreen().catch(() => {});
    renderLibrary();
  });

  // Photo controls
  el("photo-prev").addEventListener("click", () => stepSibling(-1));
  el("photo-next").addEventListener("click", () => stepSibling(1));
  el("photo-zoom").addEventListener("click", () => {
    const active = gallery.active;
    if (!active || !active.isPhoto) return;
    const zoomed = active.media.classList.toggle("zoomed");
    el("viewer-stage").classList.toggle("photo-zoomed", zoomed);
    el("photo-zoom").lastChild.textContent = zoomed ? "Fit screen" : "Actual size";
  });

  // Keyboard shortcuts (Search `/` and Cinema Player controls)
  document.addEventListener("keydown", (event) => {
    const inField = /INPUT|TEXTAREA|SELECT/.test(event.target.tagName || "");
    if (event.key === "/" && !event.altKey && !event.ctrlKey && !event.metaKey && !inField && !document.querySelector("dialog[open]")) {
      event.preventDefault();
      el("vault-search").focus();
      return;
    }
    if (!el("viewer").open || !gallery.active) return;
    resetViewerIdle();
    if (gallery.active.isPhoto) {
      if (event.key === "ArrowLeft") stepSibling(-1);
      else if (event.key === "ArrowRight") stepSibling(1);
      return;
    }
    const v = gallery.active.media;
    if (event.key === " " || event.key.toLowerCase() === "k") {
      event.preventDefault();
      togglePlay();
    } else if (event.key === "ArrowLeft" || event.key.toLowerCase() === "j") {
      event.preventDefault();
      v.currentTime = Math.max(0, v.currentTime - 10);
    } else if (event.key === "ArrowRight" || event.key.toLowerCase() === "l") {
      event.preventDefault();
      if (Number.isFinite(v.duration)) v.currentTime = Math.min(v.duration, v.currentTime + 10);
    } else if (event.key.toLowerCase() === "m") {
      toggleMute();
    } else if (event.key.toLowerCase() === "f") {
      el("viewer-fullscreen").click();
    }
  });

  renderLibrary();
}
