// Ferah UI. Plain JS, no dependencies, no network access.
// Security: every string coming from the system (process names, sensor
// labels, theme names) is escaped before it touches innerHTML.
"use strict";

(() => {
  const { invoke } = window.__TAURI__.core;
  const { listen } = window.__TAURI__.event;
  const MODE = document.body.dataset.mode;
  const $ = (id) => document.getElementById(id);

  const BUILTIN_THEMES = ["glass-dark", "glass-light", "aurora", "nord", "dracula", "mono"];
  const THEME_NAMES = { "glass-dark": "Glass Dark", "glass-light": "Glass Light", aurora: "Aurora", nord: "Nord", dracula: "Dracula", mono: "Mono" };
  const DEV_CATS = ["ai", "container", "ide", "runtime", "database", "build", "simulator", "browser"];
  const RELAX_CATS = ["ai", "container", "simulator", "database", "runtime", "build", "ide", "browser", "apps"];
  const HIST = 90;

  const S = {
    snap: null,
    groups: [],
    settings: null,
    userThemes: [],
    hist: { cpu: [], mem: [], gpu: [] },
    tab: "overview",
    expanded: new Set(),
    sort: "memory",
    query: "",
    showSystem: false,
    armed: new Map(), // action id -> expiry timestamp
    lang: "en",
    info: null,
    lastMetrics: 0,
    ollama: null,
    ports: null,
    security: null,
    battery: null,
    clean: { items: null, scanning: false, busy: new Set() },
  };

  // Stroke icons (24x24 grid, 2px stroke). No emoji anywhere in the UI.
  const ICON_PATHS = {
    check: '<path d="M20 6 9 17l-5-5"/>',
    zap: '<path d="M13 2 4 14h7l-1 8 9-12h-7l1-8z"/>',
    alert: '<path d="M12 3 2 20h20L12 3z"/><path d="M12 10v4"/><path d="M12 17.5v.01"/>',
    octagon: '<path d="M8 2h8l6 6v8l-6 6H8l-6-6V8z"/><path d="M12 8v4"/><path d="M12 16v.01"/>',
    lock: '<rect x="5" y="11" width="14" height="10" rx="2"/><path d="M8 11V7a4 4 0 0 1 8 0v4"/>',
    x: '<path d="M6 6l12 12M18 6 6 18"/>',
    chevron: '<path d="m9 6 6 6-6 6"/>',
    external: '<path d="M15 3h6v6"/><path d="M10 14 21 3"/><path d="M21 14v5a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5"/>',
    sparkle: '<path d="M12 3v4M12 17v4M3 12h4M17 12h4M5.6 5.6l2.8 2.8M15.6 15.6l2.8 2.8M5.6 18.4l2.8-2.8M15.6 8.4l2.8-2.8"/>',
    help: '<circle cx="12" cy="12" r="9"/><path d="M9.6 9.3a2.5 2.5 0 1 1 3.4 2.4c-.6.3-1 .8-1 1.5v.3"/><path d="M12 16.8v.01"/>',
    refresh: '<path d="M21 12a9 9 0 1 1-2.6-6.4"/><path d="M21 4v5h-5"/>',
    trash: '<path d="M4 7h16"/><path d="M10 11v6M14 11v6"/><path d="M6 7l1 13h10l1-13"/><path d="M9 7V4h6v3"/>',
  };
  const icon = (name, cls = "") =>
    `<svg class="i ${cls}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${ICON_PATHS[name]}</svg>`;

  // ------------------------------------------------------------ helpers
  const esc = (v) =>
    String(v).replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);

  function t(key, params) {
    const dict = window.I18N[S.lang] || window.I18N.en;
    let s = dict[key] ?? window.I18N.en[key] ?? key;
    if (params) for (const [k, v] of Object.entries(params)) s = s.split(`{${k}}`).join(v);
    return s;
  }

  function bytes(b, digits) {
    if (b == null || !isFinite(b)) return "—";
    const u = ["B", "KB", "MB", "GB", "TB"];
    let i = 0;
    while (b >= 1024 && i < u.length - 1) { b /= 1024; i++; }
    const d = digits ?? (b >= 100 || i === 0 ? 0 : 1);
    return `${b.toFixed(d)} ${u[i]}`;
  }
  const rate = (b) => `${bytes(b)}/s`;
  const pct = (v) => (v == null || !isFinite(v) ? "—" : `${Math.round(v)}%`);
  function temp(c) {
    if (c == null) return "—";
    return S.settings?.temp_unit === "f" ? `${Math.round(c * 9 / 5 + 32)}°F` : `${Math.round(c)}°C`;
  }
  function duration(sec) {
    const d = Math.floor(sec / 86400), h = Math.floor((sec % 86400) / 3600), m = Math.floor((sec % 3600) / 60);
    return d ? `${d}d ${h}h` : h ? `${h}h ${m}m` : `${m}m`;
  }
  const clamp = (v, a, b) => Math.max(a, Math.min(b, v));
  function setText(id, v) { const el = $(id); if (el && el.textContent !== v) el.textContent = v; }
  function setWidth(id, p) { const el = $(id); if (el) el.style.width = `${clamp(p || 0, 0, 100)}%`; }

  let toastTimer;
  function toast(msg) {
    const el = $("toast");
    if (!el) return;
    el.textContent = msg;
    el.classList.add("show");
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => el.classList.remove("show"), 3200);
  }

  // Two-step confirmation without modal dialogs.
  function isArmed(id) {
    const exp = S.armed.get(id);
    if (exp && exp > Date.now()) return true;
    S.armed.delete(id);
    return false;
  }
  function arm(id) {
    S.armed.set(id, Date.now() + 5000);
    setTimeout(() => { if (!isArmed(id)) renderDynamic(); }, 5100);
    renderDynamic();
  }

  // ------------------------------------------------------------ i18n + theme
  function applyLanguage() {
    const pref = S.settings?.language || "auto";
    S.lang = pref === "auto" ? ((navigator.language || "en").toLowerCase().startsWith("tr") ? "tr" : "en") : pref;
    document.documentElement.lang = S.lang;
    if (MODE === "main") invoke("set_ui_language", { lang: S.lang }).catch(() => {});
    document.querySelectorAll("[data-i18n]").forEach((el) => { el.textContent = t(el.dataset.i18n); });
    document.querySelectorAll("[data-i18n-title]").forEach((el) => { el.title = t(el.dataset.i18nTitle); });
    const search = $("search");
    if (search) search.placeholder = t("search");
  }

  let appliedVars = [];
  function applyTheme() {
    const id = S.settings?.theme || "glass-dark";
    const root = document.documentElement;
    appliedVars.forEach((k) => root.style.removeProperty(k));
    appliedVars = [];
    const user = S.userThemes.find((th) => th.id === id);
    if (user) {
      root.dataset.theme = user.dark ? "glass-dark" : "glass-light";
      for (const [k, v] of Object.entries(user.vars)) {
        // Already validated by the backend; checked again here.
        if (/^--[a-z0-9-]{1,38}$/.test(k) && /^[a-zA-Z0-9 #%.,()+\/-]{1,120}$/.test(v) && !/url|var|image|expression/i.test(v)) {
          root.style.setProperty(k, v);
          appliedVars.push(k);
        }
      }
    } else {
      root.dataset.theme = BUILTIN_THEMES.includes(id) ? id : "glass-dark";
    }
    invoke("set_appearance", { dark: root.dataset.theme !== "glass-light" }).catch(() => {});
  }

  // ------------------------------------------------------------ SVG bits
  function ring(id, value, label, unit) {
    const el = $(id);
    if (!el) return;
    const r = 50, c = 2 * Math.PI * r, arc = c * 0.75;
    if (!el.firstChild) {
      el.innerHTML = `
        <svg viewBox="0 0 120 120">
          <defs><linearGradient id="${id}-g" x1="0" y1="0" x2="1" y2="1">
            <stop offset="0" stop-color="var(--accent-3)"/><stop offset=".55" stop-color="var(--accent)"/><stop offset="1" stop-color="var(--accent-2)"/>
          </linearGradient></defs>
          <circle class="track" cx="60" cy="60" r="${r}" fill="none" stroke-width="10" stroke-linecap="round" stroke-dasharray="${arc} ${c}"/>
          <circle class="bar" cx="60" cy="60" r="${r}" fill="none" stroke="url(#${id}-g)" stroke-width="10" stroke-linecap="round" stroke-dasharray="${arc} ${c}" stroke-dashoffset="${arc}"/>
        </svg>
        <div class="ring-center"><div class="ring-value num"><span></span><small>${esc(unit)}</small></div><div class="ring-label"></div></div>`;
    }
    const v = clamp(value || 0, 0, 100);
    el.querySelector(".bar").setAttribute("stroke-dashoffset", String(arc * (1 - v / 100)));
    el.querySelector(".ring-value span").textContent = Math.round(v);
    el.querySelector(".ring-label").textContent = label;
  }

  function sparkPath(data, w, h, max) {
    if (data.length < 2) return { line: "", area: "" };
    const step = w / (HIST - 1);
    const off = (HIST - data.length) * step;
    const pts = data.map((v, i) => [off + i * step, h - 2 - (clamp(v, 0, max) / max) * (h - 6)]);
    let line = `M${pts[0][0].toFixed(1)},${pts[0][1].toFixed(1)}`;
    for (let i = 1; i < pts.length; i++) {
      const [x0, y0] = pts[i - 1], [x1, y1] = pts[i], mx = (x0 + x1) / 2;
      line += ` C${mx.toFixed(1)},${y0.toFixed(1)} ${mx.toFixed(1)},${y1.toFixed(1)} ${x1.toFixed(1)},${y1.toFixed(1)}`;
    }
    const area = `${line} L${pts[pts.length - 1][0].toFixed(1)},${h} L${pts[0][0].toFixed(1)},${h} Z`;
    return { line, area };
  }

  function renderSpark() {
    const el = $("spark");
    if (!el) return;
    const W = 300, H = 54;
    const series = [["cpu", "var(--accent)"], ["mem", "var(--accent-2)"], ["gpu", "var(--accent-3)"]];
    let html = "<defs>";
    series.forEach(([k, col]) => {
      html += `<linearGradient id="sg-${k}" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="${col}" stop-opacity=".28"/><stop offset="1" stop-color="${col}" stop-opacity="0"/></linearGradient>`;
    });
    html += "</defs>";
    series.forEach(([k, col]) => {
      const { line, area } = sparkPath(S.hist[k], W, H, 100);
      if (!line) return;
      html += `<path d="${area}" fill="url(#sg-${k})"/><path d="${line}" fill="none" stroke="${col}" stroke-width="1.6" vector-effect="non-scaling-stroke" stroke-linecap="round"/>`;
    });
    el.innerHTML = html;
  }

  // ------------------------------------------------------------ overview
  function renderOverview(s) {
    const m = s.memory;
    const memPct = (m.used / m.total) * 100;
    ring("ring-cpu", s.cpu.usage, t("cpu"), "%");
    ring("ring-mem", memPct, t("ram"), "%");
    const cpuTemp = s.temps.cpu != null ? ` · ${temp(s.temps.cpu)}` : "";
    setText("cpu-sub", `${t("cores", { n: s.cpu.cores.length })}${cpuTemp}`);
    const memSub = $("mem-sub");
    if (memSub) {
      memSub.innerHTML = `${esc(bytes(m.used))} / ${esc(bytes(m.total, 0))} <span class="badge ${esc(m.pressure)}">${esc(t("pressure_" + m.pressure))}</span>`;
    }

    // GPU
    if (s.gpu && s.gpu.usage != null) {
      setText("gpu-val", pct(s.gpu.usage));
      setText("gpu-name", s.gpu.name.replace(/^Apple /, ""));
      setText("gpu-sub", s.gpu.memory_used != null ? t("gpu_mem", { v: bytes(s.gpu.memory_used) }) : "\u00a0");
      setWidth("gpu-bar", s.gpu.usage);
    } else {
      setText("gpu-val", "—");
      setText("gpu-sub", t("no_gpu"));
    }

    // Temperature
    if (s.temps.cpu != null) {
      setText("temp-val", temp(s.temps.cpu));
      const sub = $("temp-sub");
      if (sub) {
        const th = s.temps.thermal;
        const cls = th === "serious" ? "warn" : th === "critical" ? "critical" : "";
        sub.innerHTML = th
          ? `${esc(t("thermal"))} <span class="badge ${cls}">${esc(t("thermal_" + th))}</span>`
          : esc(s.temps.max != null ? t("hottest", { v: temp(s.temps.max) }) : "\u00a0");
      }
      setWidth("temp-bar", ((s.temps.cpu - 30) / (s.temps.critical_at - 30)) * 100);
      $("temp-meter")?.classList.toggle("hot", s.temps.cpu >= s.temps.warn_at);
    } else {
      setText("temp-val", "—");
      setText("temp-sub", t("no_sensor"));
    }

    setText("net-rx", rate(s.network.rx_rate));
    setText("net-tx", rate(s.network.tx_rate));

    if (s.disk) {
      const used = s.disk.total - s.disk.available;
      setText("disk-val", pct((used / s.disk.total) * 100));
      setText("disk-sub", t("free", { v: bytes(s.disk.available) }));
      setWidth("disk-bar", (used / s.disk.total) * 100);
    }

    // Memory composition
    const parts = [
      ["mem_app", m.app, "var(--accent)"],
      ["mem_wired", m.wired, "var(--accent-2)"],
      ["mem_compressed", m.compressed, "var(--warn)"],
      ["mem_cached", m.cached, "var(--faint)"],
    ].filter((p) => p[1] > 0);
    const stack = $("mem-stack");
    if (stack) {
      stack.innerHTML = parts.map(([, v, c]) => `<i style="width:${((v / m.total) * 100).toFixed(2)}%;background:${c}"></i>`).join("");
      $("mem-legend").innerHTML = parts
        .map(([k, v, c]) => `<div><span><span class="dot" style="background:${c}"></span>${esc(t(k))}</span><b>${esc(bytes(v))}</b></div>`)
        .join("");
    }
    setText("swap-info", m.swap_total > 0 ? t("swap", { v: `${bytes(m.swap_used)} / ${bytes(m.swap_total, 0)}` }) : "");
    setText("load-info", t("load", { v: s.cpu.load.map((x) => x.toFixed(2)).join(" ") }));

    renderSpark();
    renderIssues(s);
  }

  function findGroup(key) { return S.groups.find((g) => g.key === key); }

  function renderIssues(s) {
    const el = $("issues");
    if (!el) return;
    const issues = s.health.issues;
    if (!issues.length) {
      el.innerHTML = `<div class="all-good"><span class="ico">${icon("check")}</span><span>${esc(t("all_good"))}</span></div>`;
      return;
    }
    el.innerHTML = issues.map((i) => {
      let msg, action = "";
      const ico = icon(i.level === "info" ? "zap" : i.level === "critical" ? "octagon" : "alert");
      switch (i.code) {
        case "mem_pressure": msg = t(`issue_mem_pressure_${i.level}`); break;
        case "hot": msg = t("issue_hot", { v: temp(i.value) }); break;
        case "throttling": msg = t(`issue_throttling_${i.level}`); break;
        case "cpu_high": msg = t("issue_cpu_high", { v: pct(i.value) }); break;
        case "swap_high": msg = t("issue_swap_high", { v: bytes(i.value) }); break;
        case "heavy_group": {
          msg = t("issue_heavy_group", { name: i.name, v: bytes(i.value) });
          const g = findGroup(i.key);
          if (g) action = groupButtons(g, true);
          break;
        }
        default: msg = i.code;
      }
      return `<div class="issue ${esc(i.level)}"><span class="ico">${ico}</span><span class="txt">${esc(msg)}</span>${action}</div>`;
    }).join("");
  }

  function relaxPlan() {
    const cats = S.settings?.relax || [];
    const groups = S.groups.filter((g) => g.killable && cats.includes(g.category));
    return { groups, memory: groups.reduce((a, g) => a + g.memory, 0) };
  }

  function renderRelax() {
    const btn = $("relax-btn");
    if (!btn) return;
    const plan = relaxPlan();
    const armed = isArmed("relax");
    btn.classList.toggle("armed", armed);
    btn.disabled = plan.groups.length === 0 && S.groups.length > 0;
    setText("relax-t1", armed ? t("sure") : t("relax"));
    setText("relax-t2", armed
      ? t("relax_confirm", { n: plan.groups.length })
      : plan.groups.length ? t("relax_frees", { v: bytes(plan.memory) }) : S.groups.length ? t("relax_none") : "\u00a0");
  }

  // ------------------------------------------------------------ process rows
  function groupButtons(g, compact) {
    if (!g.killable) return `<span class="lock" title="${esc(t("protected"))}">${icon("lock")}</span>`;
    let html = "";
    if (g.ollama) {
      const id = `unload:${g.key}`;
      html += `<button class="btn sm" data-action="unload" data-id="${esc(id)}">${esc(t("unload"))}</button> `;
    }
    const id = `kill:${g.key}`;
    const armed = isArmed(id);
    if (compact) {
      html += `<button class="btn sm ${armed ? "stop" : "danger"}" data-action="kill-group" data-key="${esc(g.key)}" data-id="${esc(id)}">${esc(armed ? t("confirm_stop") : t("stop"))}</button>`;
    } else {
      html += `<button class="btn x" data-action="kill-group" data-key="${esc(g.key)}" data-id="${esc(id)}" title="${esc(t("stop"))}" aria-label="${esc(t("stop"))}">${icon("x")}</button>`;
    }
    return html;
  }

  function confirmCell(action, id, attrs) {
    return `<span class="confirm">
      <button class="btn sm ghost" data-action="disarm" data-id="${esc(id)}">${esc(t("cancel"))}</button>
      <button class="btn sm stop" data-action="${action}" data-id="${esc(id)}" ${attrs}>${esc(t("confirm_stop"))}</button>
    </span>`;
  }

  function heatColor(g) {
    const total = S.snap?.memory.total || 1;
    const share = g.memory / total;
    if (share > 0.2 || g.cpu > 150) return "var(--bad)";
    if (share > 0.08 || g.cpu > 60) return "var(--warn)";
    return "transparent";
  }

  function groupRow(g, showChip) {
    const open = S.expanded.has(g.key);
    const canExpand = g.count > 1;
    let html = `<div class="row ${open ? "open" : ""}" data-action="${canExpand ? "expand" : ""}" data-key="${esc(g.key)}">
      <span class="chev">${canExpand ? icon("chevron") : ""}</span>
      <span class="name heat" style="--c:${heatColor(g)}">${showChip ? `<span class="cdot cat-${esc(g.category)}" title="${esc(t("cat_" + g.category))}"></span>` : ""}<span class="n" title="${esc(g.name)}">${esc(g.name)}</span>${g.count > 1 ? `<span class="count num">×${g.count}</span>` : ""}</span>
      ${isArmed(`kill:${g.key}`)
        ? confirmCell("kill-group", `kill:${g.key}`, `data-key="${esc(g.key)}"`)
        : `<span class="c num">${esc(pct(g.cpu))}</span>
      <span class="m num">${esc(bytes(g.memory))}</span>
      <span class="act">${groupButtons({ ...g, ollama: false }, false)}</span>`}
    </div>`;
    if (open) {
      for (const p of g.procs) {
        const id = `killp:${p.pid}:${p.start}`;
        const armed = isArmed(id);
        html += `<div class="row sub">
          <span></span>
          <span class="name"><span class="n">${esc(p.name)}</span><span class="pid num">${p.pid}</span></span>
          ${armed
            ? confirmCell("kill-proc", id, `data-pid="${p.pid}" data-start="${p.start}"`)
            : `<span class="c num">${esc(pct(p.cpu))}</span>
          <span class="m num">${esc(bytes(p.memory))}</span>
          <span class="act">${g.killable ? `<button class="btn x" data-action="kill-proc" data-pid="${p.pid}" data-start="${p.start}" data-id="${esc(id)}" title="${esc(t("stop"))}" aria-label="${esc(t("stop"))}">${icon("x")}</button>` : ""}</span>`}
        </div>`;
      }
    }
    return html;
  }

  function listHead() {
    return `<div class="list-head"><span></span><span>${esc(t("col_name"))}</span><span>${esc(t("col_cpu"))}</span><span>${esc(t("col_mem"))}</span><span></span></div>`;
  }

  function renderProcesses() {
    const el = $("proc-list");
    if (!el) return;
    if (!S.groups.length) { el.innerHTML = `<div class="empty">${esc(t("loading"))}</div>`; return; }
    const q = S.query.trim().toLowerCase();
    let gs = S.groups.filter((g) => (S.showSystem || g.category !== "system"));
    if (q) gs = gs.filter((g) => g.name.toLowerCase().includes(q) || g.procs.some((p) => p.name.toLowerCase().includes(q) || String(p.pid) === q));
    gs = [...gs].sort((a, b) => (S.sort === "cpu" ? b.cpu - a.cpu : b.memory - a.memory)).slice(0, 80);
    el.innerHTML = gs.length ? listHead() + gs.map((g) => groupRow(g, true)).join("") : `<div class="empty">${esc(t("no_results"))}</div>`;
  }

  function renderDev() {
    const el = $("dev-list");
    if (!el) return;
    const sections = DEV_CATS.map((cat) => {
      const gs = S.groups.filter((g) => g.category === cat).sort((a, b) => b.memory - a.memory);
      return { cat, gs, mem: gs.reduce((a, g) => a + g.memory, 0) };
    }).filter((s) => s.gs.length);
    if (!sections.length) {
      el.innerHTML = S.groups.length
        ? `<div class="card empty"><div class="big">${icon("sparkle")}</div><b>${esc(t("dev_empty_title"))}</b><div style="margin-top:4px">${esc(t("dev_empty"))}</div></div>`
        : `<div class="card empty">${esc(t("loading"))}</div>`;
      return;
    }
    el.innerHTML = sections.map(({ cat, gs, mem }) => {
      const killable = gs.filter((g) => g.killable);
      const id = `killcat:${cat}`;
      const armed = isArmed(id);
      return `<div class="card list cat-${esc(cat)}">
        <div class="section-head">
          <span class="title"><span class="dot"></span>${esc(t("cat_" + cat))}</span>
          <span class="total num">${esc(bytes(mem))}</span>
          ${killable.length ? (armed
            ? `<button class="btn sm ghost" data-action="disarm" data-id="${esc(id)}">${esc(t("cancel"))}</button><button class="btn sm stop" data-action="kill-cat" data-cat="${esc(cat)}" data-id="${esc(id)}">${esc(t("confirm_stop_n", { n: killable.length }))}</button>`
            : `<button class="btn sm danger" data-action="kill-cat" data-cat="${esc(cat)}" data-id="${esc(id)}">${esc(t("stop_all"))}</button>`) : ""}
        </div>
        ${gs.slice(0, 20).map((g) => groupRow(g, false)).join("")}
      </div>`;
    }).join("");
  }


  // ------------------------------------------------------------ battery & security
  function renderBattery() {
    const card = $("battery-card");
    if (!card) return;
    const b = S.battery;
    card.hidden = !b;
    if (!b) return;
    setText("battery-val", `${Math.round(b.percent)}%`);
    setWidth("battery-bar", b.percent);
    const state = b.charging ? t("bat_charging") : b.plugged ? t("bat_plugged") : t("bat_on_battery");
    setText("battery-right", state);
    const meta = [];
    if (b.watts != null && !b.plugged) meta.push(t("bat_draw", { v: `${b.watts.toFixed(1)} W` }));
    if (b.minutes_left != null && !b.plugged) meta.push(t("bat_left", { v: duration(b.minutes_left * 60) }));
    if (b.health != null) meta.push(t("bat_health", { v: `${Math.round(b.health)}%` }));
    if (b.cycles != null) meta.push(t("bat_cycles", { n: b.cycles }));
    setText("battery-meta", meta.join(" · "));
  }

  function renderSecurity() {
    const el = $("security-list");
    if (!el) return;
    if (!S.security) { el.innerHTML = `<div class="check unknown"><span class="st">${icon("refresh", "spin")}</span><span class="lbl">${esc(t("checking"))}</span></div>`; return; }
    el.innerHTML = S.security.map((c) => {
      const ic = c.status === "ok" ? "check" : c.status === "warn" ? "alert" : "help";
      let val = t(`sec_${c.status}`);
      if (c.id === "exposed_ports") val = c.value ? t("sec_exposed_n", { n: c.value }) : t("sec_none");
      return `<div class="check ${esc(c.status)}"><span class="st">${icon(ic)}</span><span class="lbl">${esc(t("sec_" + c.id))}</span><span class="val">${esc(val)}</span></div>`;
    }).join("");
  }

  // ------------------------------------------------------------ ollama
  const GB = 1024 ** 3;
  function fitOf(size) {
    const m = S.snap?.memory;
    if (!m) return null;
    const loaded = (S.ollama?.loaded || []).reduce((a, x) => a + x.size, 0);
    const budget = m.total * 0.75;
    const free = m.total - Math.max(0, m.used - loaded) - 1.5 * GB;
    const need = size * 1.2 + 0.5 * GB;
    if (need <= Math.min(budget, free)) return "ok";
    if (need <= budget) return "tight";
    return "no";
  }

  function renderOllama() {
    const card = $("ollama-card");
    if (!card) return;
    const o = S.ollama;
    card.hidden = !(o && o.reachable);
    if (card.hidden) return;
    let html = `<div class="section-head cat-ai"><span class="title"><span class="dot"></span>${esc(t("ollama_models"))}</span></div>`;
    html += `<div class="sub-head">${esc(t("ollama_loaded"))}</div>`;
    if (!o.loaded.length) html += `<div class="card-sub">${esc(t("ollama_none_loaded"))}</div>`;
    for (const m of o.loaded) {
      html += `<div class="mrow"><span class="n" title="${esc(m.name)}">${esc(m.name)}</span>
        <span class="sz num">${esc(bytes(m.size))}</span>
        <button class="btn sm" data-action="ollama-unload" data-name="${esc(m.name)}">${esc(t("unload"))}</button></div>`;
    }
    if (o.installed.length) {
      html += `<div class="sub-head">${esc(t("ollama_installed"))}</div>`;
      for (const m of o.installed) {
        const f = fitOf(m.size);
        const meta = [m.params, m.quant].filter(Boolean).join(" · ");
        html += `<div class="mrow"><span class="n" title="${esc(m.name)}">${esc(m.name)}${meta ? ` <span class="meta">${esc(meta)}</span>` : ""}</span>
          <span class="sz num">${esc(bytes(m.size))}</span>
          ${f ? `<span class="fit ${f}" title="${esc(t("fit_hint"))}">${esc(t("fit_" + f))}</span>` : "<span></span>"}</div>`;
      }
      html += `<div class="card-sub">${esc(t("fit_hint"))}</div>`;
    }
    card.innerHTML = html;
  }

  // ------------------------------------------------------------ ports
  function renderPorts() {
    const card = $("ports-card");
    if (!card) return;
    const ports = S.ports;
    let html = `<div class="section-head"><span class="title">${esc(t("ports_title"))}</span>${ports ? `<span class="total num">${ports.length}</span>` : ""}</div>`;
    if (!ports) html += `<div class="card-sub">${esc(t("loading"))}</div>`;
    else if (!ports.length) html += `<div class="card-sub">${esc(t("ports_none"))}</div>`;
    else {
      for (const p of ports) {
        const id = `killport:${p.pid}:${p.port}`;
        const armed = isArmed(id);
        const badge = `<span class="net-badge ${p.exposed ? "exposed" : ""}" title="${esc(p.addr)}">${esc(p.exposed ? t("port_exposed") : t("port_local"))}</span>`;
        html += `<div class="prow"><span class="port num">${p.port}</span><span class="n" title="${esc(p.name)} (${p.pid})">${esc(p.name)}</span>
          ${armed ? confirmCell("kill-port", id, `data-pid="${p.pid}" data-start="${p.start}"`)
            : `${badge}<span class="act">${p.killable ? `<button class="btn x" data-action="kill-port" data-id="${esc(id)}" data-pid="${p.pid}" data-start="${p.start}" title="${esc(t("stop"))}" aria-label="${esc(t("stop"))}">${icon("x")}</button>` : `<span class="lock" title="${esc(t("protected"))}">${icon("lock")}</span>`}</span>`}
        </div>`;
      }
      if (ports.some((p) => p.exposed)) html += `<div class="card-sub">${esc(t("ports_exposed_hint"))}</div>`;
    }
    card.innerHTML = html;
  }

  // ------------------------------------------------------------ cleaner
  function renderCleaner() {
    const card = $("clean-card");
    if (!card) return;
    const c = S.clean;
    let html = `<div class="section-head"><span class="title">${esc(t("clean_title"))}</span>
      <button class="btn sm" data-action="clean-scan" ${c.scanning ? "disabled" : ""}>${c.scanning ? icon("refresh", "spin") : icon("refresh")}${esc(c.items ? t("rescan") : t("scan"))}</button></div>`;
    if (!c.items) {
      html += `<div class="note">${esc(t("clean_intro"))}</div>`;
    } else if (!c.items.length) {
      html += `<div class="card-sub">${esc(t("clean_nothing"))}</div>`;
    } else {
      const total = c.items.reduce((a, i) => a + i.size, 0);
      html += `<div class="card-sub">${esc(t("clean_total", { v: bytes(total) }))}</div>`;
      const services = c.items.filter((i) => i.kind === "service");
      const caches = c.items.filter((i) => i.kind === "cache");
      if (services.length) html += `<div class="sub-head">${esc(t("clean_services"))}</div>` + services.map(cleanItem).join("");
      if (caches.length) html += `<div class="sub-head">${esc(t("clean_caches"))}</div>` + caches.map(cleanItem).join("");
      html += `<div class="note">${esc(t("clean_trash_note"))}</div>`;
    }
    card.innerHTML = html;
  }

  function cleanItem(i) {
    const id = `clean:${i.id}`;
    const armed = isArmed(id);
    const working = S.clean.busy.has(i.id);
    const why = i.reason ? `<div class="why">${esc(t("why_" + i.reason))}</div>` : "";
    const related = (i.related || []).map((r) => `<div class="path" title="${esc(r.display)}">${esc(r.display)} · ${esc(bytes(r.size))}</div>`).join("");
    let acts;
    if (i.busy) acts = `<span class="meta">${esc(t("clean_busy", { name: i.busy }))}</span>`;
    else if (working) acts = `<button class="btn sm" disabled>${icon("refresh", "spin")}</button>`;
    else if (armed) acts = `<button class="btn sm ghost" data-action="disarm" data-id="${esc(id)}">${esc(t("cancel"))}</button><button class="btn sm stop" data-action="clean-item" data-id="${esc(id)}" data-item="${esc(i.id)}">${esc(t("move_to_trash"))}</button>`;
    else acts = `<button class="btn sm danger" data-action="clean-item" data-id="${esc(id)}" data-item="${esc(i.id)}">${icon("trash")}${esc(i.kind === "service" ? t("remove") : t("clean"))}</button>`;
    return `<div class="citem"><div class="top"><span class="n" title="${esc(i.name)}">${esc(i.name)}</span><span class="sz num">${esc(bytes(i.size))}</span></div>
      ${why}<div class="path" title="${esc(i.display)}">${esc(i.display)}</div>${related}<div class="acts">${acts}</div></div>`;
  }

  // ------------------------------------------------------------ polling (only while visible)
  const visibleNow = () => Date.now() - S.lastMetrics < 12000;
  async function pollTools(force) {
    if (MODE !== "main" || (!force && !visibleNow())) return;
    try {
      if (S.tab === "dev") {
        const [o, p] = await Promise.all([invoke("ollama_status"), invoke("list_ports")]);
        S.ollama = o; S.ports = p;
        renderOllama(); renderPorts();
      } else if (S.tab === "overview") {
        const [b, sec] = await Promise.all([invoke("battery_info"), invoke("security_checks")]);
        S.battery = b; S.security = sec;
        renderBattery(); renderSecurity();
      }
    } catch (e) { console.error(e); }
  }
  setInterval(() => pollTools(false), 5000);

  // ------------------------------------------------------------ settings view
  function renderSettings() {
    const st = S.settings;
    if (!st) return;
    const sel = $("theme-select");
    if (sel) {
      sel.innerHTML =
        `<optgroup label="${esc(t("themes_builtin"))}">${BUILTIN_THEMES.map((id) => `<option value="${id}">${esc(THEME_NAMES[id])}</option>`).join("")}</optgroup>` +
        (S.userThemes.length ? `<optgroup label="${esc(t("themes_user"))}">${S.userThemes.map((th) => `<option value="${esc(th.id)}">${esc(th.name)}</option>`).join("")}</optgroup>` : "");
    }
    document.querySelectorAll("[data-setting]").forEach((el) => {
      const v = st[el.dataset.setting];
      if (el.type === "checkbox") el.checked = !!v;
      else el.value = String(v);
    });
    const checks = $("relax-checks");
    if (checks) {
      checks.innerHTML = RELAX_CATS.map((c) =>
        `<label><input type="checkbox" data-relax="${c}" ${st.relax.includes(c) ? "checked" : ""}/><span class="chip cat-${c}">${esc(t("cat_" + c))}</span></label>`
      ).join("");
    }
    $("btn-pin")?.classList.toggle("on", !!st.always_on_top);
    const about = $("about");
    if (about && S.info) {
      about.innerHTML = `<b>Ferah ${esc(S.info.version)}</b><br>${esc(t("about"))}<br><a data-action="open-repo">${esc(t("source"))} ${icon("external", "inline")}</a>`;
    }
  }

  async function saveSettings(patch) {
    const next = { ...S.settings, ...patch };
    try {
      S.settings = await invoke("set_settings", { settings: next });
    } catch (e) {
      toast(String(e));
    }
    onSettingsChanged();
  }

  function onSettingsChanged() {
    applyLanguage();
    applyTheme();
    if (MODE === "main") { renderSettings(); renderDynamic(); }
    if (S.snap) render(S.snap);
  }

  // ------------------------------------------------------------ widget
  function renderWidget(s) {
    const memPct = (s.memory.used / s.memory.total) * 100;
    setText("w-cpu", pct(s.cpu.usage)); setWidth("w-cpu-bar", s.cpu.usage);
    setText("w-mem", pct(memPct)); setWidth("w-mem-bar", memPct);
    const g = s.gpu?.usage;
    setText("w-gpu", g != null ? pct(g) : "—"); setWidth("w-gpu-bar", g || 0);
    setText("w-temp", temp(s.temps.cpu)); setWidth("w-temp-bar", s.temps.cpu != null ? ((s.temps.cpu - 30) / (s.temps.critical_at - 30)) * 100 : 0);
    $("w-temp-meter")?.classList.toggle("hot", (s.temps.cpu || 0) >= s.temps.warn_at);
    setText("w-rx", rate(s.network.rx_rate));
    setText("w-tx", rate(s.network.tx_rate));
    const h = $("w-health");
    if (h) h.textContent = s.health.level === "good" ? t("healthy") : s.health.level === "warn" ? t("under_load") : t("critical");
  }

  // ------------------------------------------------------------ main render
  function renderDynamic() {
    if (MODE !== "main") return;
    renderRelax();
    if (S.tab === "processes") renderProcesses();
    if (S.tab === "dev") { renderDev(); renderPorts(); renderOllama(); renderCleaner(); }
    if (S.tab === "overview" && S.snap) renderIssues(S.snap);
  }

  function render(s) {
    if (MODE === "widget") { renderWidget(s); return; }
    const pill = $("health");
    if (pill) {
      pill.className = `pill ${s.health.level}`;
      pill.textContent = s.health.level === "good" ? t("healthy") : s.health.level === "warn" ? t("under_load") : t("critical");
    }
    if (S.tab === "overview") renderOverview(s);
    renderDynamic();
    setText("self-usage", t("self_usage", { cpu: `${s.own.cpu.toFixed(1)}%`, mem: bytes(s.own.memory) }));
    setText("uptime", t("uptime", { v: duration(s.system.uptime) }));
  }

  function onSnapshot(s) {
    S.snap = s;
    S.lastMetrics = Date.now();
    if (s.groups) S.groups = s.groups;
    const push = (k, v) => { const a = S.hist[k]; a.push(v ?? 0); if (a.length > HIST) a.shift(); };
    push("cpu", s.cpu.usage);
    push("mem", (s.memory.used / s.memory.total) * 100);
    push("gpu", s.gpu?.usage ?? 0);
    render(s);
  }

  // ------------------------------------------------------------ actions
  function reportKill(r, extra) {
    const parts = [];
    if (r.models_unloaded) parts.push(t("toast_unloaded", { n: r.models_unloaded }));
    if (r.processes || r.signalled) parts.push(t("toast_killed", { n: r.processes ?? r.signalled }));
    if (r.refused) parts.push(t("toast_refused", { n: r.refused }));
    if (extra) parts.push(extra);
    toast(parts.length ? parts.join(" · ") : t("toast_nothing"));
  }

  async function killTargets(targets) {
    try {
      const r = await invoke("kill_targets", { targets });
      reportKill(r);
    } catch (e) { toast(String(e)); }
  }

  const actions = {
    async "relax"() {
      if (!isArmed("relax")) { arm("relax"); return; }
      S.armed.delete("relax");
      const plan = relaxPlan();
      const r = await invoke("relax", { categories: S.settings.relax });
      reportKill(r, plan.memory ? t("toast_freed", { v: bytes(r.freed_estimate) }) : null);
      renderRelax();
    },
    "kill-group"(el) {
      const id = el.dataset.id;
      if (!isArmed(id)) { arm(id); return; }
      S.armed.delete(id);
      const g = findGroup(el.dataset.key);
      if (g) killTargets(g.targets);
    },
    "kill-proc"(el) {
      const id = el.dataset.id;
      if (!isArmed(id)) { arm(id); return; }
      S.armed.delete(id);
      killTargets([[Number(el.dataset.pid), Number(el.dataset.start)]]);
    },
    "kill-cat"(el) {
      const id = el.dataset.id;
      if (!isArmed(id)) { arm(id); return; }
      S.armed.delete(id);
      const cat = el.dataset.cat;
      // Ollama models are unloaded instead of killing the server.
      invoke("relax", { categories: [cat] }).then((r) => reportKill(r, r.freed_estimate ? t("toast_freed", { v: bytes(r.freed_estimate) }) : null));
    },
    async "unload"() {
      const n = await invoke("unload_ollama");
      toast(n == null ? t("toast_ollama_off") : t("toast_unloaded", { n }));
    },
    async "ollama-unload"(el) {
      const ok = await invoke("ollama_unload", { name: el.dataset.name });
      toast(ok ? t("toast_unloaded", { n: 1 }) : t("toast_ollama_off"));
      pollTools(true);
    },
    "kill-port"(el) {
      const id = el.dataset.id;
      if (!isArmed(id)) { arm(id); renderPorts(); return; }
      S.armed.delete(id);
      killTargets([[Number(el.dataset.pid), Number(el.dataset.start)]]).then(() => setTimeout(() => pollTools(true), 800));
    },
    async "clean-scan"() {
      S.clean.scanning = true; renderCleaner();
      try { S.clean.items = await invoke("clean_scan"); } catch (e) { toast(String(e)); }
      S.clean.scanning = false; renderCleaner();
    },
    async "clean-item"(el) {
      const id = el.dataset.id;
      if (!isArmed(id)) { arm(id); renderCleaner(); return; }
      S.armed.delete(id);
      const itemId = el.dataset.item;
      S.clean.busy.add(itemId); renderCleaner();
      try {
        const r = await invoke("clean_item", { id: itemId });
        if (r.error) toast(r.error.startsWith("busy:") ? t("clean_busy", { name: r.error.slice(5) }) : t("clean_failed", { e: r.error }));
        else {
          toast(t("clean_done", { n: r.moved, v: bytes(r.freed) }));
          S.clean.items = S.clean.items.filter((i) => i.id !== itemId);
        }
      } catch (e) { toast(String(e)); }
      S.clean.busy.delete(itemId); renderCleaner();
    },
    "open-speedtest"() { invoke("open_target", { target: "speedtest" }); },
    "disarm"(el) { S.armed.delete(el.dataset.id); renderDynamic(); if (S.tab === "dev") { renderPorts(); renderCleaner(); } },
    "expand"(el) {
      const k = el.dataset.key;
      S.expanded.has(k) ? S.expanded.delete(k) : S.expanded.add(k);
      renderDynamic();
    },
    "toggle-widget"() { invoke("toggle_widget"); },
    "toggle-pin"() { saveSettings({ always_on_top: !S.settings.always_on_top }); },
    "toggle-system"(el) { S.showSystem = !S.showSystem; el.classList.toggle("active", S.showSystem); renderProcesses(); },
    "hide"() { invoke("hide_self"); },
    "open-main"() { invoke("open_main"); },
    "open-themes"() { invoke("open_target", { target: "themes" }); },
    "open-repo"() { invoke("open_target", { target: "repo" }); },
    "quit"() { invoke("quit"); },
  };

  document.addEventListener("click", (e) => {
    const el = e.target.closest("[data-action]");
    if (el && el.dataset.action && actions[el.dataset.action]) {
      // Buttons inside an expandable row must not toggle it.
      if (el.tagName === "BUTTON") e.stopPropagation();
      actions[el.dataset.action](el);
      return;
    }
    const tab = e.target.closest("[data-tab]");
    if (tab) switchTab(tab.dataset.tab);
    const sort = e.target.closest("[data-sort]");
    if (sort) {
      S.sort = sort.dataset.sort;
      document.querySelectorAll("[data-sort]").forEach((b) => b.classList.toggle("active", b === sort));
      renderProcesses();
    }
  });

  document.addEventListener("dblclick", (e) => {
    if (MODE === "widget" && !e.target.closest("button")) invoke("open_main");
  });

  document.addEventListener("change", (e) => {
    const el = e.target;
    if (el.dataset.setting) {
      const key = el.dataset.setting;
      const val = el.type === "checkbox" ? el.checked : el.dataset.number !== undefined ? Number(el.value) : el.value;
      saveSettings({ [key]: val });
    } else if (el.dataset.relax) {
      const set = new Set(S.settings.relax);
      el.checked ? set.add(el.dataset.relax) : set.delete(el.dataset.relax);
      saveSettings({ relax: [...set] });
    } else if (el.id === "autostart") {
      invoke("set_autostart", { enabled: el.checked }).then((v) => { el.checked = v; }).catch((err) => { el.checked = !el.checked; toast(String(err)); });
    }
  });

  $("search")?.addEventListener("input", (e) => { S.query = e.target.value; renderProcesses(); });

  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      if (S.query) { S.query = ""; $("search").value = ""; renderProcesses(); }
      else invoke("hide_self");
    }
    if ((e.metaKey || e.ctrlKey) && /^[1-4]$/.test(e.key)) switchTab(["overview", "processes", "dev", "settings"][Number(e.key) - 1]);
  });

  function switchTab(tab) {
    S.tab = tab;
    const tabs = ["overview", "processes", "dev", "settings"];
    document.querySelectorAll("[data-tab]").forEach((b) => b.classList.toggle("active", b.dataset.tab === tab));
    document.querySelectorAll(".view").forEach((v) => v.classList.toggle("active", v.id === `view-${tab}`));
    const slider = document.querySelector(".tab-slider");
    if (slider) slider.style.transform = `translateX(${tabs.indexOf(tab) * 100}%)`;
    if (tab === "settings") {
      invoke("user_themes").then((th) => { S.userThemes = th; renderSettings(); });
      invoke("get_autostart").then((v) => { const el = $("autostart"); if (el) el.checked = v; });
    }
    if (S.snap) render(S.snap);
    if (tab === "dev") { renderPorts(); renderOllama(); renderCleaner(); }
    if (tab === "overview") { renderBattery(); renderSecurity(); }
    pollTools(true);
  }

  // ------------------------------------------------------------ boot
  async function boot() {
    S.info = await invoke("app_info").catch(() => null);
    if (S.info?.os === "linux") document.documentElement.classList.add("os-linux");
    S.settings = await invoke("get_settings");
    S.userThemes = await invoke("user_themes").catch(() => []);
    onSettingsChanged();
    await listen("metrics", (e) => onSnapshot(e.payload));
    await listen("settings", (e) => { S.settings = e.payload; onSettingsChanged(); });
    await listen("arm-relax", () => { switchTab("overview"); arm("relax"); });
    await listen("relaxed", (e) => reportKill(e.payload, e.payload.freed_estimate ? t("toast_freed", { v: bytes(e.payload.freed_estimate) }) : null));
    const snap = await invoke("get_snapshot");
    if (snap) onSnapshot(snap);
    if (MODE === "main") { renderSecurity(); pollTools(true); }
  }

  boot().catch((e) => console.error(e));
})();
