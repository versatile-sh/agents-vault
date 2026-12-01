const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const content = document.getElementById("tray-content");
const message = document.getElementById("tray-message");
const refreshButton = document.getElementById("refresh-usage");
const names = { claude: "Claude Code", codex: "Codex", grok: "Grok", antigravity: "Antigravity" };
let refreshing = false;
let requestedHeight = 0;
let revision = 0;

function node(tag, className, text) {
  const result = document.createElement(tag);
  if (className) result.className = className;
  if (text != null) result.textContent = text;
  return result;
}

function icon(path) {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("aria-hidden", "true");
  const line = document.createElementNS(svg.namespaceURI, "path");
  line.setAttribute("d", path);
  svg.append(line);
  return svg;
}

function duration(seconds) {
  const minutes = Math.max(0, Math.ceil(seconds / 60));
  if (minutes >= 1440) return `${Math.floor(minutes / 1440)}d ${Math.floor(minutes % 1440 / 60)}h`;
  if (minutes >= 60) return `${Math.floor(minutes / 60)}h ${minutes % 60}m`;
  return `${minutes}m`;
}

function meter(label, window) {
  if (!window) return null;
  const percent = Math.max(0, Math.min(100, window.percent));
  const result = node("div", "tray-meter");
  result.dataset.level = percent >= 90 ? "high" : percent >= 70 ? "warn" : "ok";
  result.setAttribute("role", "meter");
  result.setAttribute("aria-label", `${label} limit used`);
  result.setAttribute("aria-valuemin", "0");
  result.setAttribute("aria-valuemax", "100");
  result.setAttribute("aria-valuenow", String(percent));
  const top = node("div", "tray-meter-top");
  top.append(node("span", "", label), node("strong", "", `${Math.round(percent)}% used`));
  const track = node("div", "tray-track");
  const fill = node("span", "tray-fill");
  fill.style.width = `${percent}%`;
  track.append(fill);
  result.append(top, track);
  if (window.resets_at) result.append(node("p", "tray-reset", `Resets in ${duration(window.resets_at - Date.now() / 1000)}`));
  return result;
}

function showError(error) {
  message.textContent = String(error);
  message.hidden = false;
  fit();
}

async function act(button, task) {
  button.disabled = true;
  button.setAttribute("aria-busy", "true");
  try {
    await task();
    button.dataset.state = "success";
  } catch (error) {
    button.dataset.state = "error";
    showError(error);
  } finally {
    button.disabled = false;
    button.removeAttribute("aria-busy");
  }
}

function account(row) {
  const result = node("section", "tray-account");
  const head = node("div", "tray-account-head");
  const identity = node("div", "tray-account-name");
  const label = node("h2", "", row.label);
  if (row.default) label.append(node("span", "tray-default", "Default"));
  identity.append(label, node("p", "", [names[row.harness] ?? row.harness, row.status?.plan].filter(Boolean).join(" · ")));
  const needsLogin = row.login && row.status?.logged_in === false;
  const open = node("button", "tray-icon-button");
  open.type = "button";
  open.title = needsLogin ? "Manage sign-in in Vault" : `Open terminal for ${row.label}`;
  open.setAttribute("aria-label", open.title);
  open.append(icon("M8 4h12v12M20 4 8 16M4 8v12h12"));
  open.addEventListener("click", () => act(open, async () => {
    if (needsLogin) await invoke("tray_action", { action: "open" });
    else {
      await invoke("open_account", { id: row.id });
      await invoke("tray_action", { action: "hide" });
    }
  }));
  const badge = node("span", "tray-badge");
  badge.setAttribute("aria-hidden", "true");
  const mark = node("span", "agent-icon");
  mark.dataset.harness = row.harness;
  badge.append(mark);
  head.append(badge, identity, open);
  result.append(head);
  if (needsLogin) {
    const note = node("p", "tray-unavailable", "Sign in again to update usage.");
    note.dataset.error = "true";
    result.append(note);
    return result;
  }
  const limits = row.limits;
  const groups = limits?.groups?.length ? limits.groups : limits ? [limits] : [];
  let shown = false;
  for (const group of groups) {
    const section = node("div", "tray-group");
    if (group.name) section.append(node("p", "tray-group-name", group.name));
    for (const [label, window] of [["5 hours", group.session], ["7 days", group.weekly]]) {
      const usage = meter(label, window);
      if (usage) { section.append(usage); shown = true; }
    }
    result.append(section);
  }
  if (!shown) result.append(node("p", "tray-unavailable", !row.login ? "API key · pay as you go" : "Usage unavailable · refresh to retry"));
  if (limits?.captured_at && Date.now() / 1000 - limits.captured_at > 300) {
    result.append(node("p", "tray-reset", `Cached ${duration(Date.now() / 1000 - limits.captured_at)} ago`));
  }
  return result;
}

function render(snapshot) {
  document.getElementById("summary").textContent = `Limits used · ${snapshot.accounts.length} account${snapshot.accounts.length === 1 ? "" : "s"}`;
  content.replaceChildren(...snapshot.accounts.map(account));
  if (!snapshot.accounts.length) content.append(node("p", "tray-empty", "Add an account in Vault to see its usage here."));
  for (const provider of snapshot.providers) {
    const button = node("button", "tray-provider");
    button.append(node("span", "", provider.label));
    button.type = "button";
    button.title = `Open ${provider.label}`;
    button.addEventListener("click", () => act(button, async () => {
      await invoke("open_provider", { id: provider.id, tool: provider.tool, model: null });
      await invoke("tray_action", { action: "hide" });
    }));
    content.append(button);
  }
  content.setAttribute("aria-busy", "false");
  fit();
}

function fit() {
  requestAnimationFrame(() => {
    const height = Math.ceil(document.querySelector(".tray-header").getBoundingClientRect().height
      + content.scrollHeight + document.querySelector(".tray-footer").getBoundingClientRect().height
      + (message.hidden ? 0 : message.getBoundingClientRect().height) + 18);
    if (height !== requestedHeight) {
      requestedHeight = height;
      invoke("tray_resize", { height }).catch(() => {});
    }
  });
}

async function load(refresh = false) {
  if (refreshing) return;
  const version = ++revision;
  if (refresh) {
    refreshing = true;
    refreshButton.disabled = true;
    refreshButton.setAttribute("aria-busy", "true");
  }
  message.hidden = true;
  try {
    const snapshot = await invoke("tray_snapshot", { refresh });
    if (version === revision) render(snapshot);
    refreshButton.dataset.state = "success";
  } catch (error) {
    refreshButton.dataset.state = "error";
    content.setAttribute("aria-busy", "false");
    showError(error);
  } finally {
    if (refresh) {
      refreshing = false;
      refreshButton.disabled = false;
      refreshButton.removeAttribute("aria-busy");
    }
  }
}

refreshButton.addEventListener("click", () => load(true));
for (const button of document.querySelectorAll("[data-action]")) {
  button.addEventListener("click", () => act(button, () => invoke("tray_action", { action: button.dataset.action })));
}
document.addEventListener("keydown", (event) => {
  if (event.key === "Escape") invoke("tray_action", { action: "hide" }).catch(showError);
});
document.addEventListener("contextmenu", (event) => event.preventDefault());
listen("tray-opened", () => { requestedHeight = 0; load(); refreshButton.focus({ preventScroll: true }); });
listen("ledger-changed", () => load());
document.fonts.ready.then(fit);
load();
