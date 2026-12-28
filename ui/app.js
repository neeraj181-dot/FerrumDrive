"use strict";

const el = (id) => document.getElementById(id);
const tauri = window.__TAURI__;
const templates = {
  file: [{ name: "All files", extensions: ["*"] }],
  recovery: [{ name: "FerrumDrive recovery", extensions: ["fdr"] }],
};
const model = { snapshot: null, working: false, bridge: null, auth: null };

function size(bytes) {
  const units = ["B", "KiB", "MiB", "GiB", "TiB"];
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) { value /= 1024; unit++; }
  return `${unit ? value.toFixed(value < 10 ? 1 : 0) : value} ${units[unit]}`;
}

const pageTitles = {
  vault: "Cinema Home",
  library: "File Manager",
  transfers: "Transfers",
  connection: "Telegram",
  settings: "Drive Settings",
  recovery: "Recovery",
};

function syncNavActive() {
  for (const tab of document.querySelectorAll(".rail nav .nav")) {
    let active = false;
    if (tab.dataset.page) {
      if (tab.dataset.page === "library" && gallery.page === "library") {
        active = !["Videos", "Photos", "Recent"].includes(gallery.category);
      } else {
        active = tab.dataset.page === gallery.page;
      }
    } else if (tab.dataset.navCategory) {
      active = gallery.page === "library" && gallery.category === tab.dataset.navCategory;
    }
    tab.classList.toggle("here", active);
    if (active) tab.setAttribute("aria-current", "page");
    else tab.removeAttribute("aria-current");
  }
}

function navigate(id, keepSearch = false) {
  gallery.page = id;
  if (id === "vault" && !keepSearch) el("vault-search").value = "";
  el("topbar-section").textContent = pageTitles[id] || "FerrumDrive";
  syncTransferIndicator();
  renderLibrary();
  for (const section of document.querySelectorAll(".page")) section.hidden = section.id !== id;
  syncNavActive();
}

for (const button of document.querySelectorAll("[data-page]")) {
  button.addEventListener("click", () => {
    if (button.dataset.page === "library") {
      gallery.category = "All";
      gallery.folderFilter = "ALL";
    }
    navigate(button.dataset.page);
  });
}

for (const button of document.querySelectorAll("[data-nav-category]")) {
  button.addEventListener("click", () => {
    el("vault-search").value = "";
    gallery.category = button.dataset.navCategory;
    gallery.folderFilter = "ALL";
    gallery.limit = 72;
    navigate("library");
  });
}

function feedback(message, error = false, progress = false) {
  el("feedback").hidden = !message;
  el("feedback").classList.toggle("error", error);
  el("feedback-text").textContent = message || "";
  el("progress").hidden = !progress;
  if (progress) el("progress").removeAttribute("value");
}

function authentication(stage) {
  model.auth = stage;
  el("credentials").hidden = stage !== "credentials";
  el("verify-code").hidden = stage !== "code";
  el("verify-password").hidden = stage !== "password";
  el("new-sign-in").textContent = stage ? "Restart sign-in" : "Sign in with Telegram";
  if (stage) {
    const next = { credentials: "api-id", code: "code", password: "password" };
    el(next[stage]).focus();
  }
}

function availability() {
  const state = model.snapshot;
  for (const button of document.querySelectorAll("[data-action]")) button.disabled = model.working || !state;
  if (!state || model.working) return;
  const connectedVault = state.online && state.channel;
  el("upload").disabled = !connectedVault;
  el("drop-zone").disabled = !connectedVault;
  el("mount").disabled = !connectedVault;
  el("create-channel").disabled = !state.online || state.channel;
  el("restore-channel").disabled = !connectedVault;
  el("new-sign-in").disabled = !!state.mounted;
  el("preferences").querySelector("button").disabled = !!state.mounted;
  el("pick-bridge").disabled = !!state.mounted;
  el("bridge-hash").disabled = !!state.mounted;
  el("save-bridge").disabled = !!state.mounted;
  el("clear-bridge").disabled = !!state.mounted;
  el("clear-bridge").hidden = !(model.bridge || el("bridge-hash").value.trim() || state.settings.bridge_path);
  el("invite-form").querySelector("input").disabled = !connectedVault;

}

function render(populateSettings = false) {
  const state = model.snapshot;
  if (!state) { availability(); return; }
  el("drive-letter").textContent = `${state.settings.letter}:`;
  el("drive-state").textContent = state.mounted ? "Mounted" : "Unmounted";
  el("drive-detail").textContent = state.mounted ? `Read/Write Explorer SSD on ${state.mounted}:`
    : state.online && state.channel ? "Ready for Explorer browsing, reading, and writing." : "Connect your private channel to mount.";
  el("mount").hidden = Boolean(state.mounted);
  el("explorer").hidden = !state.mounted;
  el("unmount").hidden = !state.mounted;
  el("topbar-storage").classList.toggle("mounted", Boolean(state.mounted));
  el("topbar-storage-label").textContent = state.mounted
    ? `Mounted ${state.mounted}:`
    : `Drive ${state.settings.letter}:`;
  const syncPill = el("sync-pill");
  if (state.reconnecting) {
    syncPill.hidden = false;
    syncPill.textContent = "Reconnecting…";
  } else if (state.sync_pending > 0) {
    syncPill.hidden = false;
    syncPill.textContent = `Syncing ${state.sync_pending}`;
  } else {
    syncPill.hidden = true;
    syncPill.textContent = "";
  }
  el("footer-status").textContent = `Encrypted cache limit · ${size(state.settings.cache_mib * 1024 * 1024)}`;
  el("rail-dot").classList.toggle("on", state.online);
  el("rail-status").textContent = state.online ? "Telegram connected" : state.reconnecting ? "Reconnecting…" : "Offline";
  el("data-path").textContent = state.root;
  el("account-state").textContent = state.online ? "Telegram connected" : state.session ? "Saved session is available" : "Offline";
  el("connect").hidden = !state.session || state.online;
  el("disconnect").hidden = !state.online;
  el("channel-state").textContent = state.channel ? "Dedicated channel is configured" : "Create a private broadcast channel for this vault.";
  if (populateSettings) {
    el("letter").value = state.settings.letter;
    el("cache-mib").value = String(state.settings.cache_mib);
    el("opt-startup").checked = Boolean(state.settings.start_with_windows ?? state.startup_registered);
    el("opt-automount").checked = Boolean(state.settings.auto_mount);
    el("opt-autoreconnect").checked = state.settings.auto_reconnect !== false;
    model.bridge = state.settings.bridge_path || null;
    el("bridge-path").textContent = model.bridge || "No executable selected";
    el("bridge-hash").value = state.settings.bridge_hash || "";
  }

  updateLibrary(state.files, state.folders);
  if (gallery.page === "vault") drawHome();
  availability();
}

async function refresh(populate = false) {
  model.snapshot = await tauri.core.invoke("status");
  render(populate);
}
async function work(pending, callback, success, progress = false, populate = false) {
  if (model.working) return;
  model.working = true;
  availability();
  if (pending) feedback(pending, false, progress);
  try {
    const result = await callback();
    await refresh(populate);
    if (result !== false && success) feedback(success); else feedback("");
  } catch (error) {
    feedback(String(error), true);
    try { await refresh(); } catch { /* Keep the original error visible. */ }
  } finally {
    model.working = false;
    availability();
  }
}
function simple(button, command, pending, success) {
  el(button).addEventListener("click", () => work(pending, () => tauri.core.invoke(command), success));
}


const transferRows = new Map();
const phases = {
  finalizing: "Finalizing", preparing: "Preparing", receiving: "Receiving from Explorer", transferring: "Transferring",
  verifying: "Verifying", pausing: "Pausing after the current chunk", paused: "Paused",
  cancelling: "Cancelling", cancelled: "Cancelled", failed: "Failed", complete: "Complete",
};
let confirmationId = null;
let transferPollRunning = false;
let priorTerminal = "";
let currentTransfers = [];
function syncTransferIndicator() {
  const active = currentTransfers.filter((item) => !terminal(item.phase));
  const count = active.length;
  el("transfer-badge").hidden = !count;
  el("transfer-badge").textContent = count || "";
  el("transfer-float").hidden = !count || gallery.page === "transfers";
  el("float-label").textContent = count === 1 ? phases[active[0].phase] + " · " + active[0].name : count + " active transfers";
  el("transfer-overview").textContent = count ? count + " active" : currentTransfers.length ? currentTransfers.length + " in this session" : "";
}
const terminal = (phase) => ["cancelled", "failed", "complete"].includes(phase);

async function controlTransfer(id, action, confirmed = false) {
  try {
    await tauri.core.invoke("transfer_action", { id, action, confirmed });
    await pollTransfers();
  } catch (error) { feedback(String(error), true); }
}

function createTransferRow(item) {
  const row = document.createElement("article");
  row.className = "transfer";
  const title = document.createElement("h3");
  const status = document.createElement("p");
  const stats = document.createElement("p");
  const meter = document.createElement("progress");
  meter.max = 100;
  meter.setAttribute("aria-label", "Transfer progress");
  const detail = document.createElement("p");
  detail.className = "hint";
  const controls = document.createElement("div");
  controls.className = "inline transfer-controls";
  const buttons = Object.fromEntries(["Pause", "Resume", "Cancel"].map((label) => {
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = label;
    button.addEventListener("click", () => {
      if (label !== "Cancel") { void controlTransfer(item.id, label.toLowerCase()); return; }
      confirmationId = item.id;
      el("cancel-transfer-detail").textContent = `Discard temporary data for ${item.name}? Your source and completed files are kept.`;
      el("cancel-transfer-dialog").returnValue = "keep";
      el("cancel-transfer-dialog").showModal();
    });
    controls.append(button);
    return [label, button];
  }));
  const verify = document.createElement("form");
  verify.className = "inline transfer-controls";
  const input = document.createElement("input");
  input.required = true;
  input.inputMode = "numeric";
  input.pattern = "[0-9]+";
  input.placeholder = "Source size in bytes";
  input.setAttribute("aria-label", "Source size in bytes");
  const submit = document.createElement("button");
  submit.textContent = "Confirm source size";
  verify.append(input, submit);
  verify.addEventListener("submit", async (event) => {
    event.preventDefault();
    const bytes = Number(input.value);
    if (!Number.isSafeInteger(bytes)) return;
    try { await tauri.core.invoke("confirm_transfer_size", { id: item.id, bytes }); }
    catch (error) { feedback(String(error), true); }
  });
  row.append(title, status, stats, meter, detail, verify, controls);
  return { row, title, status, stats, meter, detail, verify, buttons };
}

async function pollTransfers() {
  if (transferPollRunning) return;
  transferPollRunning = true;
  try {
    const items = await tauri.core.invoke("list_transfers");
    currentTransfers = items;
    el("transfer-empty").hidden = items.length > 0;
    syncTransferIndicator();
    const current = new Set(items.map((item) => item.id));
    for (const [id, view] of transferRows) {
      if (!current.has(id)) { view.row.remove(); transferRows.delete(id); }
    }
    for (const item of [...items].reverse()) {
      let view = transferRows.get(item.id);
      if (!view) {
        view = createTransferRow(item);
        transferRows.set(item.id, view);
        el("transfer-list").prepend(view.row);
      }
      const paused = item.phase === "paused" || item.phase === "pausing";
      const stopping = item.phase === "cancelling" || item.phase === "finalizing" || terminal(item.phase);
      view.title.textContent = item.name;
      view.status.textContent = `${item.origin === "explorer" ? "Explorer" : "Vault"} ${item.direction} · ${phases[item.phase]}`;
      const percent = item.total == null ? null : item.total === 0
        ? (item.phase === "complete" ? 100 : 0) : Math.min(100, Math.floor(item.done * 100 / item.total));
      const total = item.total == null ? "" : ` of ${item.total.toLocaleString()} bytes`;
      view.stats.textContent = `${item.done.toLocaleString()} bytes${total} · ${percent == null ? "Total size unavailable" : percent + "%"} · ${size(item.bytes_per_second)}/s`;
      if (percent == null && !stopping) view.meter.removeAttribute("value"); else view.meter.value = percent ?? 0;
      view.verify.hidden = !item.needs_size || stopping;
      view.detail.hidden = !item.detail && !item.needs_size;
      view.detail.textContent = item.needs_size ? "Open Properties for the original file in Explorer and enter its size in bytes." : (item.detail ?? "");
      view.buttons.Pause.hidden = stopping || paused;
      view.buttons.Resume.hidden = stopping || !paused;
      view.buttons.Cancel.hidden = stopping;
    }
    const ended = items.filter((item) => terminal(item.phase)).map((item) => item.id + item.phase).join(",");
    if (ended !== priorTerminal && !model.working) {
      try { await refresh(); priorTerminal = ended; } catch { /* Retry after the vault releases its lock. */ }
    }
  } finally { transferPollRunning = false; }
}

async function uploadPaths(paths) {
  for (const path of paths) {
    try { await tauri.core.invoke("upload", { path }); }
    catch (error) { feedback(String(error), true); }
  }
  await pollTransfers();
}
async function upload() {
  try {
    const paths = await tauri.dialog.open({ title: "Select files to encrypt and upload", multiple: true, filters: templates.file });
    if (paths) await uploadPaths(Array.isArray(paths) ? paths : [paths]);
  } catch (error) { feedback(String(error), true); }
}
async function download(file) {
  try {
    const directory = await tauri.dialog.open({ title: "Choose where to save the decrypted copy", directory: true });
    if (directory) {
      await tauri.core.invoke("download", { id: file.id, directory });
      await pollTransfers();
    }
  } catch (error) { feedback(String(error), true); }
}

initLibrary();
if (!tauri) {
  feedback("Open FerrumDrive.exe to use the vault.", true);
  availability();
} else {
  for (let code = 69; code <= 90; code++) {
    const letter = String.fromCharCode(code);
    const option = document.createElement("option");
    option.value = letter;
    option.textContent = `${letter}:`;
    el("letter").append(option);
  }
  el("upload").addEventListener("click", upload);
  el("topbar-storage").addEventListener("click", () => {
    const state = model.snapshot;
    if (state?.mounted) el("explorer").click();
    else if (state?.online && state?.channel && model.bridge && /^[0-9a-f]{64}$/i.test(el("bridge-hash").value.trim())) el("mount").click();
    else navigate("settings");
  });

  el("new-sign-in").addEventListener("click", () => authentication("credentials"));
  el("credentials").addEventListener("submit", (event) => {
    event.preventDefault();
    const data = { apiId: el("api-id").valueAsNumber, apiHash: el("api-hash").value.trim(), phone: el("phone").value.trim() };
    el("credentials").reset();
    work("Requesting a Telegram sign-in code…", async () => {
      await tauri.core.invoke("request_code", data);
      authentication("code");
    }, "Enter the code from Telegram.");
  });
  el("verify-code").addEventListener("submit", (event) => {
    event.preventDefault();
    const code = el("code").value;
    el("verify-code").reset();
    work("Verifying code…", async () => {
      const signedIn = await tauri.core.invoke("sign_in", { code });
      authentication(signedIn ? null : "password");
      return signedIn;
    }, "Telegram connected.");
  });
  el("verify-password").addEventListener("submit", (event) => {
    event.preventDefault();
    const password = el("password").value;
    el("verify-password").reset();
    work("Verifying password…", async () => {
      try { await tauri.core.invoke("two_factor", { password }); authentication(null); }
      catch (error) { authentication("credentials"); throw error; }
    }, "Telegram connected.");
  });
  simple("connect", "connect", "Connecting to Telegram…", "Telegram connected.");
  simple("disconnect", "disconnect", "Disconnecting…", "Telegram disconnected.");
  simple("create-channel", "create_channel", "Creating a private Telegram channel…", "Dedicated channel created.");
  simple("explorer", "open_explorer", "Opening Explorer…", "Explorer opened.");
  simple("unmount", "unmount_drive", "Unmounting drive…", "Drive unmounted.");
  el("mount").addEventListener("click", () => {
    const digest = el("bridge-hash").value.trim();
    if (!model.bridge || !/^[0-9a-f]{64}$/i.test(digest)) {
      navigate("settings");
      feedback("Choose the reviewed rclone.exe and enter its verified SHA-256.", true);
      return;
    }
    work("Starting the verified Explorer bridge…", () => tauri.core.invoke("mount_drive", {
      helper: model.bridge, digest,
    }), "Explorer drive mounted.", false, true);
  });
  el("pick-bridge").addEventListener("click", () => work("", async () => {
    const path = await tauri.dialog.open({ title: "Choose the reviewed rclone.exe", filters: [{ name: "Windows executable", extensions: ["exe"] }] });
    if (!path) return false;
    model.bridge = path;
    el("bridge-path").textContent = path;
    el("bridge-hash").value = "";
    el("bridge-hash").focus();
  }, "Enter the SHA-256 of this executable and click Save bridge settings."));
  el("bridge-hash").addEventListener("input", () => availability());
  el("bridge-form").addEventListener("submit", (event) => {
    event.preventDefault();
    const digest = el("bridge-hash").value.trim();
    if (!model.bridge) {
      feedback("Choose rclone.exe before saving Explorer bridge settings.", true);
      return;
    }
    if (!/^[0-9a-f]{64}$/i.test(digest)) {
      feedback("Enter a valid 64-character hexadecimal SHA-256 digest for rclone.exe.", true);
      el("bridge-hash").focus();
      return;
    }
    work("Verifying and saving Explorer bridge settings…", () => tauri.core.invoke("bridge_settings", {
      helper: model.bridge, digest,
    }), "Explorer bridge settings verified and saved.", false, true);
  });
  el("clear-bridge").addEventListener("click", () => {
    work("Clearing Explorer bridge settings…", () => tauri.core.invoke("bridge_settings", {
      helper: null, digest: null,
    }), "Explorer bridge settings cleared.", false, true);
  });
  el("preferences").addEventListener("submit", (event) => {
    event.preventDefault();
    work("Saving drive settings…", () => tauri.core.invoke("preferences", {
      settings: {
        letter: el("letter").value,
        cache_mib: el("cache-mib").valueAsNumber,
        start_with_windows: el("opt-startup").checked,
        auto_mount: el("opt-automount").checked,
        auto_reconnect: el("opt-autoreconnect").checked,
      },
    }), "Drive settings saved.", false, true);
  });
  el("quit-app").addEventListener("click", () => {
    tauri.core.invoke("quit_app").catch((error) => feedback(String(error), true));
  });
  el("recovery-form").addEventListener("submit", (event) => {
    event.preventDefault();
    const password = el("recovery-pass").value;
    const restore = event.submitter?.value === "import";
    el("recovery-form").reset();
    work("", async () => {
      const path = restore
        ? await tauri.dialog.open({ title: "Choose the encrypted recovery file", filters: templates.recovery })
        : await tauri.dialog.save({ title: "Export encrypted recovery file", defaultPath: "FerrumDrive.fdr", filters: templates.recovery });
      if (!path) return false;
      feedback(restore ? "Unlocking and validating recovery file…" : "Encrypting recovery file…");
      await tauri.core.invoke("recovery", { path, password, restore });
    }, restore ? "Recovery metadata restored." : "Encrypted recovery file saved.");
  });
  el("invite-form").addEventListener("submit", (event) => {
    event.preventDefault();
    const invite = el("invite").value;
    el("invite-form").reset();
    work("Verifying dedicated channel…", () => tauri.core.invoke("refresh_channel", { invite }), "Dedicated channel access restored.");
  });
  el("cancel-transfer-dialog").addEventListener("close", () => {
    const id = confirmationId;
    confirmationId = null;
    if (id && el("cancel-transfer-dialog").returnValue === "discard") void controlTransfer(id, "cancel", true);
  });
  const clearDrag = () => document.body.classList.remove("dragging");
  tauri.event.listen("tauri://drag-enter", () => document.body.classList.add("dragging")).catch(() => {});
  tauri.event.listen("tauri://drag-leave", clearDrag).catch(() => {});
  tauri.event.listen("tauri://drag-drop", ({ payload }) => {
    clearDrag();
    if (!model.snapshot?.online || !model.snapshot?.channel) {
      feedback("Connect your private channel before dropping files.", true);
      return;
    }
    if (Array.isArray(payload.paths)) void uploadPaths(payload.paths);
  }).catch((error) => feedback(String(error), true));
  setInterval(() => { if (!document.hidden) void pollTransfers().catch((error) => feedback(String(error), true)); }, 400);
  setInterval(() => {
    if (!document.hidden && !model.working && (model.snapshot?.mounted || model.snapshot?.sync_pending > 0 || model.snapshot?.reconnecting)) {
      void refresh(false).catch(() => {});
    }
  }, 3000);
  refresh(true).catch((error) => feedback(String(error), true));
}





