
"use strict";

const paths = {
  home: "M3 10l9-7 9 7v10H3z M9 20v-6h6v6",
  library: "M4 5h5l2 2h9v12H4z",
  transfer: "M4 8h15m-4-4 4 4-4 4M20 16H5m4-4-4 4 4 4",
  send: "M3 11l18-7-4 16-5-5-4 3v-5z M8 13l8-5",
  drive: "M5 5h14l2 9v5H3v-5z M3 14h18 M16 17h2",
  shield: "M12 3l8 3v5c0 5-3 8-8 10-5-2-8-5-8-10V6z M9 12l2 2 4-4",
  search: "M16 16l5 5 M18 11a7 7 0 1 1-14 0 7 7 0 1 1 14 0z",
  upload: "M12 16V4m-5 5 5-5 5 5 M4 15v5h16v-5",
  download: "M12 4v12m-5-5 5 5 5-5 M4 16v4h16v-4",
  grid: "M4 4h6v6H4z M14 4h6v6h-6z M4 14h6v6H4z M14 14h6v6h-6z",
  list: "M4 6h16 M4 12h16 M4 18h16",
  close: "M6 6l12 12M18 6 6 18",
  play: "M9 5l11 7-11 7z",
  photo: "M3 4h18v16H3z M3 17l6-6 4 4 3-3 5 5 M14 8h1",
  video: "M3 5h18v14H3z M10 9l5 3-5 3z",
  document: "M5 3h9l5 5v13H5z M14 3v6h5 M8 13h8 M8 17h6",
  project: "M3 6h7l2 2h9v12H3z M8 13l-2 2 2 2m8-4 2 2-2 2",
  fullscreen: "M9 4H4v5m11-5h5v5M4 15v5h5m11-5v5h-5",
  arrow: "M5 12h14m-6-6 6 6-6 6",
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
function action(label, symbol, run, primary = false) {
  const button = make("button", primary ? "primary" : "");
  button.type = "button";
  button.append(icon(symbol), document.createTextNode(label));
  button.addEventListener("click", run);
  return button;
}
function readLocal(key) {
  try { return JSON.parse(localStorage.getItem(key)) || {}; } catch { return {}; }
}
function writeLocal(key, value) {
  try { localStorage.setItem(key, JSON.stringify(value)); } catch { /* Optional local UI state. */ }
}

const groups = [
  ["Videos", "video", /.(mp4|mov|m4v|webm|mkv|avi|wmv|mpeg|mpg|ts|ogv)$/i],
  ["Photos", "photo", /.(png|jpe?g|webp|avif|gif|bmp|ico|tiff?|heic|heif)$/i],
  ["Projects", "project", /.(zip|7z|rar|tar|gz|blend|psd|aep|prproj|fig|sketch|dwg|dxf|sln|csproj|rs|js|ts|py|html|css|ipynb|flp|als|uproject|unity|kra)$/i],
  ["Documents", "document", /./],
];
function category(file) { return groups.find((group) => group[2].test(file.name)) || groups[3]; }
function complete(file) { return file.parts === file.uploaded; }
function ownKey(file) { return file.id + ":" + file.size; }
const gallery = {
  files: [], page: "vault", category: "All", layout: "grid", limit: 72, seen: null, fingerprint: "",
  recent: readLocal("fd.cinema.recent"), playback: readLocal("fd.cinema.playback"),
  thumbs: new Map(), local: new Map(), selected: null, requested: null, active: null, previous: "vault",
};
function trimLocal(items, max) {
  return Object.fromEntries(Object.entries(items).sort((a, b) => b[1].at - a[1].at).slice(0, max));
}
function updateLibrary(files) {
  // The catalog exposes no creation dates. Only date additions observed by this UI.
  const present = new Set(files.filter(complete).map(ownKey));
  if (gallery.seen) {
    let changed = false;
    for (const key of present) if (!gallery.seen.has(key)) {
      gallery.recent[key] = { at: Date.now() };
      changed = true;
    }
    if (changed) {
      gallery.recent = trimLocal(gallery.recent, 120);
      writeLocal("fd.cinema.recent", gallery.recent);
    }
  }
  gallery.seen = present;
  const fingerprint = JSON.stringify(files.map((file) => [file.id, file.name, file.size, file.parts, file.uploaded]));
  if (gallery.fingerprint === fingerprint) return;
  gallery.fingerprint = fingerprint;
  gallery.files = files;
  renderLibrary();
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
  const cover = make("div", "cover " + symbol + " " + variant);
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
    const ext = /.([a-z0-9]{1,12})$/i.exec(file.name)?.[1].toUpperCase();
    cover.append(badge, make("span", "cover-label", ext || group));
  }
  return cover;
}
function card(file, resume = false) {
  const button = make("button", "media-card");
  button.type = "button";
  button.setAttribute("aria-label", (resume ? "Resume " : "Details for ") + file.name);
  const artwork = art(file);
  const title = make("strong", "media-title", file.name);
  title.title = file.name;
  const info = make("span", "media-meta", complete(file) ? size(file.size) : "Upload incomplete");
  if (resume) {
    const meter = make("progress", "watch-progress");
    const saved = gallery.playback[ownKey(file)];
    meter.max = saved.duration || 1;
    meter.value = saved.time;
    meter.setAttribute("aria-label", "Playback progress");
    artwork.append(meter);
  }
  button.append(artwork, title, info);
  button.addEventListener("click", () => resume ? choosePreview(file) : showDetails(file));
  return button;
}
function openCategory(group) {
  el("vault-search").value = "";
  gallery.category = group;
  gallery.limit = 72;
  navigate("library");
}
function shelf(title, files, option = {}) {
  const section = make("section", "shelf");
  const header = make("header", "shelf-header");
  header.append(make("h2", "", title));
  if (files.length && option.category) header.append(action("View all", "arrow", () => openCategory(option.category)));
  section.append(header);
  if (!files.length) {
    section.append(make("p", "shelf-empty", option.empty || "No " + title.toLowerCase() + " in your vault yet."));
  } else {
    const row = make("div", "shelf-row");
    row.tabIndex = 0;
    row.setAttribute("aria-label", title);
    row.append(...files.slice(0, 12).map((file) => card(file, option.resume)));
    section.append(row);
  }
  return section;
}
function drawHome() {
  const finished = gallery.files.filter(complete);
  const recent = recentFiles();
  const featured = recent.find((file) => category(file)[0] === "Videos") ||
    finished.filter((file) => category(file)[0] === "Videos").sort((a, b) => a.name.localeCompare(b.name))[0];
  const feature = el("featured");
  const side = el("feature-aside");
  feature.replaceChildren();
  side.replaceChildren();
  el("home-count").textContent = gallery.files.length ? gallery.files.length + (gallery.files.length === 1 ? " file" : " files") : "";
  const ambient = make("div", "feature-ambient");
  ambient.setAttribute("aria-hidden", "true");
  ambient.append(make("div", "aperture"), make("div", "aperture aperture-inner"));
  feature.append(ambient);
  const copy = make("div", "feature-copy");
  if (featured) {
    const featuredArt = art(featured, "hero-art");
    feature.append(featuredArt);
    copy.append(make("p", "label", recent.includes(featured) ? "RECENT VIDEO" : "FEATURED VIDEO"),
      make("h2", "", featured.name), make("p", "feature-meta", size(featured.size) + " · Video"));
    const controls = make("div", "hero-actions");
    controls.append(action("Play local copy", "play", () => choosePreview(featured), true),
      action("Details", "document", () => showDetails(featured)));
    copy.append(controls);
  } else {
    copy.append(make("p", "label", "ENCRYPTED LIBRARY"),
      make("h2", "", finished.length ? "Your vault at a glance" : "Your vault starts here"),
      make("p", "feature-meta", finished.length ? "Browse the files you’ve saved." : "Upload your first file to start building your library."));
    const controls = make("div", "hero-actions");
    const connected = model.snapshot?.online && model.snapshot?.channel;
    controls.append(finished.length ? action("Browse files", "library", () => openCategory("All"), true)
      : connected ? action("Choose files", "upload", upload, true)
      : action("Connect Telegram", "send", () => navigate("connection"), true));
    copy.append(controls);
  }
  feature.append(copy);
  for (const [group, symbol] of groups.filter(([name]) => name === "Videos" || name === "Photos")) {
    const count = gallery.files.filter((file) => category(file)[0] === group).length;
    const shortcut = make("button", "category-shortcut " + symbol);
    shortcut.type = "button";
    shortcut.append(icon(symbol), make("strong", "", group), make("span", "", count + (count === 1 ? " file" : " files")), icon("arrow"));
    shortcut.addEventListener("click", () => openCategory(group));
    side.append(shortcut);
  }
  const shelves = el("shelves");
  shelves.replaceChildren(
    shelf("Continue Watching", resumeFiles(), { resume: true, empty: "Videos you play from your vault will appear here." }),
    shelf("Recently Added", recent, { empty: "Completed uploads seen by this interface will appear here." }),
    ...["Videos", "Photos", "Documents", "Projects"].map((group) => shelf(group,
      finished.filter((file) => category(file)[0] === group).sort((a, b) => a.name.localeCompare(b.name)), { category: group })),
  );
}
function drawFiles() {
  const query = el("vault-search").value.trim().toLocaleLowerCase();
  const records = gallery.files.filter((file) => (gallery.category === "All" || category(file)[0] === gallery.category) &&
    (!query || file.name.toLocaleLowerCase().includes(query))).sort((a, b) => a.name.localeCompare(b.name));
  el("library-heading").textContent = query ? "Search results" : gallery.category === "All" ? "All files" : gallery.category;
  el("file-count").textContent = records.length + (records.length === 1 ? " file" : " files");
  el("grid-view").setAttribute("aria-pressed", String(gallery.layout === "grid"));
  el("list-view").setAttribute("aria-pressed", String(gallery.layout === "list"));
  const list = el("library-grid");
  list.classList.toggle("list-mode", gallery.layout === "list");
  list.replaceChildren(...records.slice(0, gallery.limit).map((file) => card(file)));
  const more = el("library-more");
  more.hidden = records.length <= gallery.limit;
  more.textContent = "Show more files (" + Math.min(records.length, gallery.limit) + " of " + records.length + ")";
  const empty = el("library-empty");
  empty.textContent = query ? "No files match your search." : "No files in this view yet.";
  empty.hidden = records.length > 0;
  const filters = el("category-filters");
  for (const button of filters.children) button.setAttribute("aria-pressed", String(button.dataset.category === gallery.category));
}
function renderLibrary() {
  if (gallery.page === "vault") drawHome();
  if (gallery.page === "library") drawFiles();
}
function showDetails(file) {
  gallery.selected = file;
  el("details-title").textContent = file.name;
  el("details-art").replaceChildren(art(file, "detail-art"));
  const [group] = category(file);
  const fields = [["Category", group], ["Size", size(file.size)], ["Status", complete(file) ? "Available" : "Upload incomplete"]];
  const added = gallery.recent[ownKey(file)];
  if (added) fields.push(["Added", new Date(added.at).toLocaleDateString()]);
  el("details-data").replaceChildren(...fields.flatMap(([key, value]) => [make("dt", "", key), make("dd", "", value)]));
  const preview = complete(file) && (group === "Videos" || group === "Photos");
  el("details-preview").hidden = !preview;
  el("details-note").textContent = preview ? "Choose a local copy for previews and playback. You can save a copy from the vault first." : "";
  el("details-download").textContent = complete(file) ? "Save copy" : "Resume upload";
  el("details-download").prepend(icon(complete(file) ? "download" : "upload"));
  el("details-download").disabled = !(model.snapshot?.online && model.snapshot?.channel);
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
    time: video.currentTime, duration: video.duration, at: Date.now(),
    finished: video.ended || video.currentTime >= Math.max(video.duration * 0.97, video.duration - 8),
  };
  gallery.playback = trimLocal(gallery.playback, 80);
  writeLocal("fd.cinema.playback", gallery.playback);
}
function thumbnail(file, image) {
  const width = image.videoWidth || image.naturalWidth;
  const height = image.videoHeight || image.naturalHeight;
  if (!width || !height) return;
  const canvas = document.createElement("canvas");
  canvas.width = Math.max(1, Math.round(480 * Math.min(1, width / height)));
  canvas.height = Math.max(1, Math.round(canvas.width * height / width));
  if (canvas.height > 480) {
    canvas.width = Math.max(1, Math.round(canvas.width * 480 / canvas.height));
    canvas.height = 480;
  }
  try {
    canvas.getContext("2d").drawImage(image, 0, 0, canvas.width, canvas.height);
    if (gallery.thumbs.size >= 48) gallery.thumbs.delete(gallery.thumbs.keys().next().value);
    gallery.thumbs.set(ownKey(file), canvas.toDataURL("image/jpeg", 0.78));
  } catch { /* An unsupported codec or image still has its file cover. */ }
}
function openViewer(file, local) {
  const modal = el("viewer");
  if (modal.open) return;
  if (el("details-modal").open) el("details-modal").close();
  const isVideo = category(file)[0] === "Videos";
  const media = make(isVideo ? "video" : "img", "viewer-media");
  const url = URL.createObjectURL(local);
  gallery.active = { file, media, url };
  el("viewer-title").textContent = file.name;
  const stage = el("viewer-stage");
  stage.replaceChildren(media);
  if (isVideo) {
    media.controls = true;
    media.preload = "metadata";
    media.addEventListener("loadedmetadata", () => {
      const saved = gallery.playback[ownKey(file)];
      if (saved && !saved.finished && Number.isFinite(media.duration)) media.currentTime = Math.min(saved.time, Math.max(0, media.duration - 1));
    });
    media.addEventListener("loadeddata", () => thumbnail(file, media), { once: true });
    media.addEventListener("ended", () => remember(file, media));
    let written = 0;
    media.addEventListener("timeupdate", () => {
      if (Math.abs(media.currentTime - written) >= 5) {
        remember(file, media);
        written = media.currentTime;
      }
    });
  } else {
    media.alt = file.name;
    media.addEventListener("load", () => thumbnail(file, media), { once: true });
  }
  media.addEventListener("error", () => stage.replaceChildren(make("p", "empty-panel", "This local file could not be decoded by the media viewer.")));
  media.src = url;
  modal.showModal();
}
function initLibrary() {
  for (const node of document.querySelectorAll("[data-icon]")) node.prepend(icon(node.dataset.icon));
  el("drop-zone").addEventListener("click", upload);
  el("transfer-float").addEventListener("click", () => navigate("transfers"));
  for (const group of ["All", "Videos", "Photos", "Documents", "Projects"]) {
    const button = make("button", "", group);
    button.type = "button";
    button.dataset.category = group;
    button.addEventListener("click", () => { gallery.category = group; gallery.limit = 72; drawFiles(); });
    el("category-filters").append(button);
  }
  el("library-more").addEventListener("click", () => { gallery.limit += 72; drawFiles(); });
  el("grid-view").addEventListener("click", () => { gallery.layout = "grid"; drawFiles(); });
  el("list-view").addEventListener("click", () => { gallery.layout = "list"; drawFiles(); });
  el("vault-search").addEventListener("input", () => {
    gallery.limit = 72;
    if (gallery.page !== "library") {
      gallery.category = "All";
      navigate("library");
    } else drawFiles();
  });
  document.addEventListener("keydown", (event) => {
    if (event.key === "/" && !event.altKey && !event.ctrlKey && !event.metaKey &&
        !/INPUT|TEXTAREA|SELECT/.test(event.target.tagName || "") && !document.querySelector("dialog[open]")) {
      event.preventDefault();
      el("vault-search").focus();
    }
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
    if (gallery.local.size >= 24) gallery.local.delete(gallery.local.keys().next().value);
    gallery.local.set(ownKey(file), local);
    openViewer(file, local);
  });
  el("viewer-fullscreen").addEventListener("click", async () => {
    try {
      if (document.fullscreenElement) await document.exitFullscreen();
      else await el("viewer").requestFullscreen();
    } catch { /* The viewer already fills the application window. */ }
  });
  el("viewer").addEventListener("close", () => {
    const active = gallery.active;
    if (!active) return;
    if (active.media.tagName === "VIDEO") {
      remember(active.file, active.media);
      active.media.pause();
      active.media.removeAttribute("src");
      active.media.load();
    }
    URL.revokeObjectURL(active.url);
    gallery.active = null;
    el("viewer-stage").replaceChildren();
    if (document.fullscreenElement) void document.exitFullscreen().catch(() => {});
    renderLibrary();
  });
  renderLibrary();
}


