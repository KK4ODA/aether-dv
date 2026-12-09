// Aether DV desktop UI (Phase C minimal UI).
//
// Talks only to the engine's local API (JSON-RPC 2.0 over WebSocket); it
// never touches ports, files or the database (ADR-0001). Every string that
// came from the air or a ratflector is untrusted: it is only ever inserted
// as text (textContent / text nodes), never as HTML.
'use strict';

// ---------------------------------------------------------------- helpers
const $ = (sel, root = document) => root.querySelector(sel);

function h(tag, attrs, ...kids) {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs || {})) {
    if (v == null || v === false) continue;
    if (k === 'class') e.className = v;
    else if (k.startsWith('on')) e.addEventListener(k.slice(2), v);
    else if (k === 'value') e.value = v;
    else e.setAttribute(k, v === true ? '' : String(v));
  }
  for (const kid of kids.flat(Infinity)) {
    if (kid == null || kid === false) continue;
    e.append(kid instanceof Node ? kid : String(kid));
  }
  return e;
}

// Draggable dividers between panes. Each pane's size is a CSS variable on
// the page, remembered per computer. `end`: the pane is on the right (or
// bottom) of its divider. Double-click or Enter puts the default back.
const SPLITS = {
  rail: { v: '--rail-w', end: false, min: 120, max: 320, dflt: 172, label: 'Width of the section list' },
  chatSide: { v: '--chat-side-w', end: true, min: 160, max: 640, dflt: 300, label: 'Width of the Heard and Transfers in progress panel' },
  msgList: { v: '--msg-list-w', end: false, min: 180, max: 640, dflt: 300, label: 'Width of the message list' },
  msgSide: { v: '--msg-side-w', end: true, min: 200, max: 640, dflt: 340, label: 'Width of the delivery panel' },
  guidesList: { v: '--guides-list-w', end: false, min: 180, max: 560, dflt: 280, label: 'Width of the radio list' },
  manualList: { v: '--manual-list-w', end: false, min: 160, max: 480, dflt: 230, label: 'Width of the manual contents' },
};
const splitKey = (name) => `aether.split.${name}`;

function setSplit(name, px, save) {
  const c = SPLITS[name];
  const n = Math.round(Math.min(c.max, Math.max(c.min, px)));
  document.documentElement.style.setProperty(c.v, `${n}px`);
  if (save) {
    try { localStorage.setItem(splitKey(name), String(n)); } catch { /* per-computer convenience */ }
  }
  return n;
}

function splitSize(name) {
  const c = SPLITS[name];
  return parseInt(getComputedStyle(document.documentElement).getPropertyValue(c.v), 10) || c.dflt;
}

function restoreSplits() {
  for (const name of Object.keys(SPLITS)) {
    let v = null;
    try { v = Number(localStorage.getItem(splitKey(name))) || null; } catch { /* none */ }
    if (v) setSplit(name, v, false);
  }
}

function resetSplit(name) {
  document.documentElement.style.removeProperty(SPLITS[name].v);
  try { localStorage.removeItem(splitKey(name)); } catch { /* none */ }
}

// A divider for pane `name`, placed in the pane's grid container (which is
// position: relative).
function splitter(name) {
  const c = SPLITS[name];
  const el = h('div', {
    class: 'split', role: 'separator', tabindex: 0, 'aria-orientation': 'vertical', 'data-split': name,
    'aria-label': c.label, 'aria-valuemin': c.min, 'aria-valuemax': c.max,
    title: 'Drag to resize. Double-click to reset.',
    style: `${c.end ? 'right' : 'left'}: calc(var(${c.v}, ${c.dflt}px) - 3px)`,
  });
  const show = () => el.setAttribute('aria-valuenow', String(splitSize(name)));
  show();
  el.addEventListener('pointerdown', (e) => {
    if (e.button !== 0) return;
    e.preventDefault();
    el.setPointerCapture(e.pointerId);
    const box = el.parentElement.getBoundingClientRect();
    document.body.classList.add('resizing');
    const move = (m) => {
      setSplit(name, c.end ? box.right - m.clientX : m.clientX - box.left, false);
      show();
    };
    const up = () => {
      el.removeEventListener('pointermove', move);
      document.body.classList.remove('resizing');
      setSplit(name, splitSize(name), true);
    };
    el.addEventListener('pointermove', move);
    el.addEventListener('pointerup', up, { once: true });
    el.addEventListener('pointercancel', up, { once: true });
  });
  el.addEventListener('dblclick', () => { resetSplit(name); show(); });
  el.addEventListener('keydown', (e) => {
    const step = e.shiftKey ? 64 : 16;
    const grow = c.end ? 'ArrowLeft' : 'ArrowRight';
    const shrink = c.end ? 'ArrowRight' : 'ArrowLeft';
    if (e.key === grow) setSplit(name, splitSize(name) + step, true);
    else if (e.key === shrink) setSplit(name, splitSize(name) - step, true);
    else if (e.key === 'Home') setSplit(name, c.min, true);
    else if (e.key === 'End') setSplit(name, c.max, true);
    else if (e.key === 'Enter') resetSplit(name);
    else return;
    e.preventDefault();
    show();
  });
  return el;
}

// Replace an element's children, flattening nested lists and skipping empty
// entries the way h() does (DOM replaceChildren would print them as text).
function fill(el, ...kids) {
  el.replaceChildren(...kids.flat(Infinity).filter((k) => k != null && k !== false));
}

const pad = (n) => String(n).padStart(2, '0');
function hms(ms) {
  const d = new Date(ms);
  return `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}`;
}
function ago(ms) {
  const s = Math.max(0, Math.round((Date.now() - ms) / 1000));
  if (s < 60) return `${s} s`;
  if (s < 3600) return `${Math.round(s / 60)} m`;
  if (s < 86400) return `${Math.round(s / 3600)} h`;
  return `${Math.round(s / 86400)} d`;
}
function kb(n) {
  return n >= 1024 ? `${(n / 1024).toFixed(1)} kB` : `${n} B`;
}

const MODES = {
  rf_slow: { mode: 'slow', label: '◇ Slow', words: 'DV slow data', rate: 122 },
  rf_fast: { mode: 'fast', label: '◆ Fast', words: 'DV fast data', rate: 350 },
  internet: { mode: 'net', label: '⌁ Internet', words: 'internet', rate: 0 },
  rf_packet: { mode: 'slow', label: '◇ Packet', words: 'packet radio', rate: 100 },
  rf_link: { mode: 'fast', label: '◆ Modem', words: 'HF or FM data modem', rate: 0 },
  rf_text: { mode: 'slow', label: '◇ MT63', words: 'MT63 text', rate: 20 },
};
const modeOf = (p) => MODES[p && p.pathKind] || MODES.rf_slow;

// Why a radio port is not sending (scheduler, docs/10 §4.4).
const WAIT_WORDS = {
  voice: 'Voice on the channel', voice_gap: 'Waiting after voice', other_mode: 'Repeater busy in another mode',
  signal: 'Channel busy', receiving: 'Receiving', incoming: 'Another station is still sending', holdoff: 'Waiting for a turn', gap: 'Leaving room for others',
  courtesy: 'Courtesy pause', paused: 'Paused by you', route: 'Held until the route is OK',
};
const GATE_WORDS = {
  open: 'Route OK', checking: 'Checking the radio', confirm: 'Confirm the route',
  held: 'Radio set for another route', blocked: 'Blocked by the radio’s UR',
};
const SCOPE_WORDS = { direct: 'Direct (simplex)', repeater: 'This repeater only', reflector: 'Linked reflector' };

function channelWords(p) {
  const c = p.channel;
  if (!c) return '';
  if (c.state === 'sending') return 'Sending';
  if (c.state === 'waiting' && c.why) {
    const w = WAIT_WORDS[c.why] || c.why;
    return c.until && ['courtesy', 'paused', 'voice_gap'].includes(c.why) ? `${w} until ${hms(c.until)}` : w;
  }
  return 'Clear';
}

const routeHeld = (p) => p.route && p.route.gate !== 'open';

const PORT_WORDS = {
  starting: 'Starting', connecting: 'Connecting', up: 'Connected', ready: 'Ready',
  backoff: 'Reconnecting', absent: 'Radio not found', lost: 'Connection lost',
  auth_failed: 'Login refused',
};

// ---------------------------------------------------------------- state
const S = {
  connected: false,
  me: '',
  ports: [],
  stations: new Map(), // callsign -> {callsign, lastHeard, software, portId}
  lines: new Map(), // chat line id -> line
  sys: [], // {at, portId, who, text, link}
  transfers: new Map(),
  messages: [],
  events: [],
  positions: new Map(),
  channel: 'all',
  view: 'chat',
  folder: 'inbox',
  msgSel: null,
  composing: false,
  relayOpen: false,
  unreadChat: 0,
  unreadMsg: 0,
  lastError: '',
  checks: new Map(), // portId -> last repeater access check result
  portOpen: null, // port whose route panel is open
  convos: loadPref('aether.convos', []), // station tabs (call signs)
  cleared: loadPref('aether.cleared', {}), // tab id -> cleared at (ms); view only
  unreadBy: new Map(), // call -> unread lines in its tab
  toChoice: '', // To in the shared tabs: '' everyone, a call, or OTHER
  pings: new Map(), // call (or CQCQCQ) -> when we pinged it
  rtt: new Map(), // ping reply line id -> round trip (ms)
  versionAsked: new Set(),
  filesDir: null, // where the engine saves received files
  ownPosition: null, // [position] from the configuration, or null
  posNote: '', // result of the last Send my position
  gps: null, // {source, state, why, beaconMin, fix: {lat, lon, at}} from [gps], or null
};

function loadPref(key, dflt) {
  try {
    const v = JSON.parse(localStorage.getItem(key));
    return v == null ? dflt : v;
  } catch {
    return dflt;
  }
}

// ---------------------------------------------------------------- engine API
const Engine = {
  ws: null,
  next: 1,
  pending: new Map(),
  retry: 1000,

  async endpoint() {
    const tauri = window.__TAURI__;
    if (tauri && tauri.core) {
      return tauri.core.invoke('engine_endpoint', {
        tokenFile: localStorage.getItem('aether.tokenFile') || null,
        api: localStorage.getItem('aether.api') || null,
      });
    }
    // Browser preview: ?api=127.0.0.1:7373&token=...
    const q = new URLSearchParams(location.search);
    return { api: q.get('api') || '127.0.0.1:7373', token: q.get('token') || '' };
  },

  async connect() {
    let ep;
    try {
      ep = await this.endpoint();
    } catch (e) {
      S.lastError = String(e);
      renderConnect();
      return;
    }
    const ws = new WebSocket(`ws://${ep.api}`);
    this.ws = ws;
    ws.onmessage = (m) => this.onMessage(m.data);
    ws.onclose = () => {
      for (const [, p] of this.pending) p.reject(new Error('engine connection closed'));
      this.pending.clear();
      if (S.connected) {
        S.connected = false;
        render();
      }
      setTimeout(() => this.connect(), this.retry);
      this.retry = Math.min(this.retry * 2, 15000);
    };
    ws.onopen = async () => {
      try {
        const hello = await this.call('system.hello', {
          clientName: 'aether-desktop', apiVersion: '0.1.0', token: ep.token,
        });
        this.retry = 1000;
        S.me = hello.profile;
        S.filesDir = hello.filesDir || null;
        S.profilePath = hello.profilePath || null;
        S.ownPosition = hello.ownPosition || null;
        S.gps = hello.gps || null;
        S.connected = true;
        S.lastError = '';
        await this.call('events.subscribe', { topics: [] });
        await loadAll();
        render();
      } catch (e) {
        S.lastError = e.message;
        renderConnect();
        ws.close();
      }
    };
  },

  call(method, params) {
    return new Promise((resolve, reject) => {
      if (!this.ws || this.ws.readyState !== WebSocket.OPEN) {
        reject(new Error('not connected to the engine'));
        return;
      }
      const id = this.next++;
      this.pending.set(id, { resolve, reject });
      this.ws.send(JSON.stringify({ jsonrpc: '2.0', id, method, params: params || {} }));
    });
  },

  onMessage(text) {
    let m;
    try {
      m = JSON.parse(text);
    } catch {
      return;
    }
    if (m.id != null && this.pending.has(m.id)) {
      const p = this.pending.get(m.id);
      this.pending.delete(m.id);
      if (m.error) p.reject(new Error(m.error.message));
      else p.resolve(m.result);
      return;
    }
    if (m.method === 'event' && m.params) onEvent(m.params.topic, m.params.data || {});
  },
};

async function loadAll() {
  const [ports, stations, transfers, events] = await Promise.all([
    Engine.call('ports.list'),
    Engine.call('stations.list'),
    Engine.call('transfers.list', { includeFinished: true }),
    Engine.call('diag.events', { limit: 50 }),
  ]);
  S.ports = ports;
  restorePieceBytes();
  restoreLink();
  restoreChatSends();
  S.stations = new Map(stations.map((s) => [s.callsign, s]));
  S.transfers = new Map(transfers.map((t) => [t.id, t]));
  S.events = events.reverse();
  for (const p of await Engine.call('stations.positions', {})) S.positions.set(p.callsign, p);
  await loadTestStatus();
  await loadChat();
  await loadMessages();
}

async function loadChat() {
  const port = S.channel === 'all' || S.channel.startsWith('call:') ? null : S.channel;
  const lines = await Engine.call('chat.history', { portId: port, limit: 300 });
  for (const l of lines) S.lines.set(l.id, l);
}

async function loadMessages() {
  S.messages = await Engine.call('messages.list', { folder: S.folder, limit: 200 });
}

// ---------------------------------------------------------------- events
let renderQueued = false;
function render() {
  if (renderQueued) return;
  renderQueued = true;
  requestAnimationFrame(() => {
    renderQueued = false;
    renderAll();
  });
}

function onEvent(topic, d) {
  switch (topic) {
    case 'port.state': {
      const p = S.ports.find((x) => x.id === d.portId);
      if (p && d.state) {
        const down = (st) => ['absent', 'lost', 'auth_failed', 'backoff'].includes(st);
        const ok = (st) => ['up', 'ready'].includes(st);
        if (ok(p.state) && down(d.state)) Sounds.play('linkLost');
        if (down(p.state) && ok(d.state)) Sounds.play('linkRestored');
      }
      if (p) {
        p.state = d.state;
        p.detail = d.detail;
      }
      break;
    }
    case 'chat.line': {
      const prev = S.lines.get(d.id);
      if (!prev && d.direction === 'in') {
        if (d.position) Sounds.play('position');
        else if (d.dst === S.me) Sounds.play('direct');
        else if (d.kind === 'text') Sounds.play('chat');
      }
      if (prev && prev.txState !== 'failed' && d.txState === 'failed') Sounds.play('failed');
      if (!S.lines.has(d.id) && d.direction === 'in' && S.view !== 'chat') S.unreadChat++;
      if (!prev && d.direction === 'in') {
        // A message addressed to us opens (or marks) that station's tab.
        if (d.dst === S.me && d.src !== S.me && d.kind === 'text') {
          if (!S.convos.includes(d.src)) openConvo(d.src, false);
          if (!(S.view === 'chat' && S.channel === `call:${d.src}`)) S.unreadBy.set(d.src, (S.unreadBy.get(d.src) || 0) + 1);
        }
        if (d.kind === 'ping_rsp') {
          const sent = S.pings.get(d.src) || S.pings.get('CQCQCQ');
          if (sent && Date.now() - sent < 120000) S.rtt.set(d.id, Date.now() - sent);
        }
      }
      if (prev && d.txState === prev.txState && prev.txReason && !d.txReason) d.txReason = prev.txReason;
      S.lines.set(d.id, d);
      break;
    }
    case 'station.heard': {
      const s = S.stations.get(d.callsign) || { callsign: d.callsign };
      if (d.software && S.versionAsked.delete(d.callsign)) {
        S.sys.push({ at: Date.now(), portId: d.portId, peer: d.callsign, who: 'Version', text: [h('span', { class: 'call' }, d.callsign), ` runs ${d.software}.`] });
      }
      if (d.software) s.software = d.software;
      else {
        s.lastHeard = Date.now();
        s.portId = d.portId;
      }
      S.stations.set(d.callsign, s);
      break;
    }
    case 'station.position':
      // Shown in chat through the chat line that carried it.
      S.positions.set(d.callsign, d);
      break;
    case 'gps.status':
      S.gps = d;
      break;
    case 'position.settings':
      // The event leaves out this computer's addresses and serial ports.
      S.posSettings = { ...(S.posSettings || {}), ...d };
      S.ownPosition = d.position ? { lat: d.position.lat, lon: d.position.lon, comment: d.position.comment } : null;
      if (PosForm && !PosForm.dirty) PosForm = null;
      break;
    case 'transfer.progress': {
      const prev = S.transfers.get(d.id);
      if (!prev || prev.state !== d.state) {
        if (d.state === 'done' && d.direction === 'receive' && d.protocol === 'legacy_file') Sounds.play('file');
        if (d.state === 'done' && d.direction === 'send' && d.protocol === 'legacy_file') Sounds.play('sent');
        if (d.state === 'failed' && d.stateReason !== 'cancelled') Sounds.play('failed');
        // The outcome of a file we sent, in that station's tab and All traffic.
        if (prev && d.direction === 'send' && d.protocol === 'legacy_file' && ['done', 'failed'].includes(d.state)) {
          S.sys.push({
            at: Date.now(), portId: d.portId, peer: d.peer, who: 'File',
            text: d.state === 'done'
              ? [`${d.filename} handed off to `, h('span', { class: 'call' }, d.peer), ': every block was acknowledged.']
              : [`${d.filename} to `, h('span', { class: 'call' }, d.peer), d.stateReason === 'cancelled' ? ' cancelled.' : ` failed${d.stateReason ? `: ${d.stateReason}` : ''}.`],
          });
        }
      }
      if (prev && prev.savedPath && !d.savedPath) d.savedPath = prev.savedPath;
      S.transfers.set(d.id, d);
      break;
    }
    case 'transfer.saved': {
      const t = S.transfers.get(d.id);
      if (t) {
        t.savedPath = d.path;
        S.sys.push({
          at: Date.now(), portId: t.portId, peer: t.peer, who: 'File', file: d.path,
          text: [`Received ${t.filename} (${kb(d.bytes != null ? d.bytes : t.totalBytes)}) from `, h('span', { class: 'call' }, t.peer), '.'],
        });
      }
      break;
    }
    case 'message.state': {
      const m = d.message;
      if (m.state === 'handed_off') Sounds.play('sent');
      if (m.state === 'failed' && m.stateReason !== 'cancelled') Sounds.play('failed');
      if (m.state === 'received') {
        Sounds.play('message');
        S.unreadMsg++;
        S.sys.push({
          at: Date.now(), portId: d.event && d.event.portId, who: 'Message',
          text: [`${m.formId === 'ICS213_US_OS' ? 'ICS-213' : 'Form'} "${m.subject || ''}" received from `, h('span', { class: 'call' }, m.src)],
          link: m.id,
        });
      }
      if (S.view === 'messages') loadMessages().then(render);
      break;
    }
    case 'ports.changed': {
      if (Array.isArray(d)) S.ports = d;
      const ids = new Set(S.ports.map((p) => p.id));
      if (S.channel !== 'all' && !S.channel.startsWith('call:') && !ids.has(S.channel)) S.channel = 'all';
      if (RflView && RflView.edit && !ids.has(RflView.edit.id)) {
        RflView.edit = null;
        drawRflForms();
      }
      break;
    }
    case 'port.route': {
      const p = S.ports.find((x) => x.id === d.portId);
      if (p) p.route = d.route;
      break;
    }
    case 'port.channel': {
      const p = S.ports.find((x) => x.id === d.portId);
      if (p) p.channel = d.channel;
      break;
    }
    case 'port.accessCheck':
      S.checks.set(d.portId, { at: Date.now(), ...d.result });
      break;
    case 'engine.event':
      S.events.push(d);
      if (S.events.length > 200) S.events.shift();
      break;
    default:
      break;
  }
  render();
}

function fmtPos(lat, lon) {
  return `${Math.abs(lat).toFixed(3)} ${lat >= 0 ? 'N' : 'S'}, ${Math.abs(lon).toFixed(3)} ${lon >= 0 ? 'E' : 'W'}`;
}

// ---------------------------------------------------------------- frame
function renderAll() {
  renderRail();
  renderRailPos();
  if (!S.connected && !['radios', 'sounds', 'ratflectors', 'manual', 'log', 'station'].includes(S.view)) {
    renderConnect();
    return;
  }
  if (!S.connected) {
    // Setup help, sound settings and the manual don't need the engine; Log says it does.
    ({ radios: renderRadios, sounds: renderSounds, ratflectors: renderRatflectors, manual: renderManual, log: renderLog, station: renderStation })[S.view]($('#main'));
    return;
  }
  $('#mycall').textContent = S.me;
  renderStrip();
  renderRail();
  renderDrawer();
  const main = $('#main');
  const views = { chat: renderChat, messages: renderMessages, transfers: renderTransfers, log: renderLog, stations: renderStations, position: renderPosition, map: renderMap, station: renderStation, ratflectors: renderRatflectors, radios: renderRadios, sounds: renderSounds, diagnostics: renderDiagnostics, manual: renderManual };
  (views[S.view] || renderChat)(main);
  if (S.portOpen) renderPort();
}

function renderStrip() {
  const strip = $('#strip');
  strip.replaceChildren(
    ...S.ports.map((p) => {
      const m = modeOf(p);
      const word = PORT_WORDS[p.state] || p.state;
      const down = ['absent', 'lost', 'auth_failed', 'backoff'].includes(p.state);
      const heard = [...S.stations.values()].filter((s) => s.portId === p.id && s.lastHeard && Date.now() - s.lastHeard < 3600e3).length;
      const r = p.route;
      const held = !down && routeHeld(p);
      const where = r && r.via === 'repeater'
        ? `${r.repeater}, ${r.scope === 'reflector' ? `reflector${r.link ? ` ${r.link.reflector}` : ''}` : 'this repeater'}`
        : null;
      const status = held ? h('span', { class: 'st pending' }, GATE_WORDS[r.gate] || r.gate) : channelWords(p);
      const label = `${p.name}, ${m.words}, ${word}${where ? `, ${where}` : ''}${held ? `, ${GATE_WORDS[r.gate]}` : ''}`;
      const kids = [
        h('span', { class: 'plate-name' }, p.name),
        h('span', { class: 'plate-mode' }, m.label),
        h('span', { class: 'plate-state' }, down ? h('span', { class: 'st fail' }, word) : word),
        h('span', { class: 'plate-nums' }, p.detail && down ? p.detail : [h('b', {}, heard), ' heard in the last hour']),
      ];
      if (r) kids.push(h('span', { class: 'plate-route' }, where || 'Direct'), h('span', { class: 'plate-chan' }, status));
      if (!r) return h('li', { class: 'plate', 'data-mode': m.mode, 'data-state': down ? 'down' : 'ok', 'aria-label': p.address ? `${label}, ${p.address}` : label, title: p.address || null }, ...kids);
      return h('li', { class: 'plate', 'data-mode': m.mode, 'data-state': down ? 'down' : held ? 'held' : 'ok' },
        h('button', { class: 'plate-btn', title: 'Route and channel details', 'aria-label': `${label}. Open route and channel`, onclick: () => openPort(p.id) }, ...kids));
    }),
    h('li', { class: 'strip-end' }, S.ports.length ? '' : 'No ports configured'));
}

function renderRail() {
  for (const a of document.querySelectorAll('.rail a')) {
    if (a.dataset.view === S.view) a.setAttribute('aria-current', 'page');
    else a.removeAttribute('aria-current');
  }
  const count = (id, n, label) => {
    const e = $(id);
    e.hidden = !n;
    e.textContent = n;
    e.setAttribute('aria-label', `${n} ${label}`);
  };
  count('#unread-chat', S.unreadChat, 'unread');
  count('#unread-msg', S.unreadMsg, 'unread');
  count('#active-xfer', [...S.transfers.values()].filter((t) => !['done', 'failed', 'cancelled'].includes(t.state)).length, 'active');
}

function renderDrawer() {
  // Only the latest event: several in a row read as one line. The full log
  // is in Diagnostics.
  const e = S.events[S.events.length - 1];
  $('#drawer').replaceChildren(...(e ? [h('span', { title: `${hms(e.at)}  ${e.message}` }, h('time', {}, hms(e.at)), e.message)] : []));
}

// A path as typed or pasted: Windows' "Copy as path" adds quotation marks.
function cleanPath(v) {
  return v.trim().replace(/^"(.*)"$/, '$1').trim();
}

// The error line on the connect screen. Not finding a token is the normal
// first-run state when the app can start the engine, so say that instead.
function connectMessage(bundled) {
  const e = S.lastError || '';
  if (!e.startsWith('No engine token found')) return e;
  const typed = cleanPath(localStorage.getItem('aether.tokenFile') || '');
  if (typed && !typed.toLowerCase().endsWith('.token')) {
    return `${typed} is not a token file. A token file is named aetherdv.token.` +
      (bundled ? ' To start the engine, put your configuration file in Configuration file above and click Start the engine.' : '');
  }
  if (bundled && !typed) return 'No engine is running yet. Enter your configuration file and click Start the engine.';
  return e;
}

// Configuration files this computer started the engine with, newest first,
// so switching radios is a pick from a list (per computer, in localStorage).
const Recent = {
  key: 'aether.configs',
  list() {
    let l = [];
    try {
      const v = JSON.parse(localStorage.getItem(this.key) || '[]');
      if (Array.isArray(v)) l = v.filter((x) => typeof x === 'string' && x);
    } catch { /* unreadable or blocked: start empty */ }
    if (!l.length) {
      try {
        const last = localStorage.getItem('aether.config');
        if (last) l = [last];
      } catch { /* blocked */ }
    }
    return l;
  },
  add(path) {
    const l = [path, ...this.list().filter((x) => x !== path)].slice(0, 8);
    try { localStorage.setItem(this.key, JSON.stringify(l)); } catch { /* blocked */ }
  },
  forget(path) {
    const l = this.list().filter((x) => x !== path);
    try { localStorage.setItem(this.key, JSON.stringify(l)); } catch { /* blocked */ }
  },
  // "tmd750.toml in C:\AetherTest\id52"
  label(path) {
    const i = Math.max(path.lastIndexOf('\\'), path.lastIndexOf('/'));
    return i < 0 ? path : `${path.slice(i + 1)} in ${path.slice(0, i) || path.slice(0, 1)}`;
  },
};

function renderConnect() {
  $('#strip').replaceChildren(h('li', { class: 'plate-empty' }, 'Not connected to the engine'));
  const tauri = window.__TAURI__ && window.__TAURI__.core;
  const bundled = !!(tauri && Shell.info && Shell.info.bundledEngine);
  const existing = $('#main .connect');
  // Keep what the operator typed and only refresh the message, unless the app
  // information arrived since the form was drawn (it adds Start the engine).
  if (existing && existing.dataset.bundled === String(bundled)) {
    $('#cx-error').textContent = connectMessage(bundled);
    return;
  }
  const typed = (id, key) => (existing && $('#' + id) ? $('#' + id).value : localStorage.getItem(key) || '');
  const tokenFile = h('input', { class: 'field', id: 'tokfile', value: typed('tokfile', 'aether.tokenFile'), placeholder: 'aetherdv.token next to your database' });
  const api = h('input', { class: 'field', id: 'apiaddr', value: typed('apiaddr', 'aether.api') || '127.0.0.1:7373' });
  const config = h('input', { class: 'field', id: 'cfgfile', value: typed('cfgfile', 'aether.config'), placeholder: 'Full path of your .toml file, e.g. C:\\AetherTest\\ic9700\\ic9700.toml' });
  const startBtn = h('button', {
    class: 'btn primary', type: 'button',
    onclick: async () => {
      $('#cx-error').textContent = '';
      const path = cleanPath(config.value);
      config.value = path;
      localStorage.setItem('aether.config', path);
      localStorage.setItem('aether.api', api.value.trim());
      startBtn.disabled = true;
      startBtn.textContent = 'Starting…';
      try {
        await tauri.invoke('engine_start', { config: path, api: api.value.trim() || null });
        Recent.add(path);
        if (Shell.info) Shell.info.engineStartedHere = true;
        Engine.retry = 1000;
        if (Engine.ws) Engine.ws.close();
        else Engine.connect();
      } catch (e) {
        $('#cx-error').textContent = String(e);
      } finally {
        startBtn.disabled = false;
        startBtn.textContent = 'Start the engine';
      }
    },
  }, 'Start the engine');
  $('#main').replaceChildren(
    h('form', {
      class: 'connect', 'aria-labelledby': 'cx-title', 'data-bundled': String(bundled),
      onsubmit: (ev) => {
        ev.preventDefault();
        tokenFile.value = cleanPath(tokenFile.value);
        localStorage.setItem('aether.tokenFile', tokenFile.value);
        localStorage.setItem('aether.api', api.value.trim());
        Engine.retry = 1000;
        if (Engine.ws) Engine.ws.close();
        else Engine.connect();
      },
    },
      h('h1', { id: 'cx-title' }, 'Connect to the Aether engine'),
      h('p', {}, 'The engine (aetherdv) owns the radios and keeps running traffic. It starts from a profile, the station\'s configuration file.'),
      tauri ? h('p', {}, 'To make a profile, or start the engine from one, open ', h('a', { href: '#station' }, 'Station'), '.') : null,
      h('p', { class: 'error-text', role: 'alert', id: 'cx-error' }, connectMessage(bundled)),
      !tauri ? h('p', {}, 'In a browser preview, pass ?api=ADDRESS&token=TOKEN in the address.') : null,
      bundled ? [
        recentPicker(config),
        h('label', {}, 'Configuration file', config),
        h('div', {}, startBtn),
        h('p', { class: 'faint' }, 'Or connect to an engine you started yourself:'),
      ] : tauri && Shell.info ? h('p', { class: 'faint' }, 'This installation has no bundled engine: start aetherdv yourself, then connect to it below.') : null,
      tauri ? h('label', {}, 'Token file', tokenFile) : null,
      tauri ? h('label', {}, 'Engine address', api) : null,
      h('div', {}, h('button', { class: bundled ? 'btn' : 'btn primary', type: 'submit' }, 'Connect'))));
}

// Pick a configuration started before; it fills Configuration file.
function recentPicker(config) {
  const list = Recent.list();
  if (!list.length) return null;
  const sel = h('select', {
    class: 'field', id: 'cfgrecent',
    onchange: () => { config.value = sel.value; },
  }, ...list.map((p) => h('option', { value: p, selected: p === config.value }, Recent.label(p))));
  if (!list.includes(config.value)) config.value = list[0];
  const forget = h('button', {
    class: 'btn quiet', type: 'button',
    title: 'Remove the selected file from this list (the file itself stays)',
    onclick: () => {
      Recent.forget(sel.value);
      const rest = Recent.list();
      config.value = rest[0] || '';
      const box = $('#cfgrecent-box');
      if (box) box.replaceWith(recentPicker(config) || h('span', { id: 'cfgrecent-box' }));
    },
  }, 'Remove from list');
  return h('div', { id: 'cfgrecent-box' },
    h('label', {}, 'Radio configuration', sel),
    h('div', {}, forget));
}

// ---------------------------------------------------------------- app shell: version and updates
// Updates are checked once shortly after start and on request; they are
// installed only when the operator clicks Install. The shell verifies each
// package's signature before installing it.
const Shell = {
  info: null, // {version, updatesConfigured, bundledEngine, engineStartedHere}
  update: null, // {version, notes, date}
  state: 'idle', // idle | checking | available | none | installing | error
  message: '',
  progress: null,

  tauri() {
    return window.__TAURI__ && window.__TAURI__.core;
  },

  async init() {
    const t = this.tauri();
    if (!t) return;
    try {
      this.info = await t.invoke('app_info');
    } catch {
      return;
    }
    if (window.__TAURI__.event) {
      window.__TAURI__.event.listen('update-progress', (e) => {
        this.progress = e.payload;
        renderUpdate();
      });
    }
    render();
    if (this.info.updatesConfigured) setTimeout(() => this.check(true), 8000);
  },

  // Stop the engine this app started, back to the start screen.
  async stopEngine() {
    const t = this.tauri();
    if (!t) return;
    if (!window.confirm('Stop the engine to start it with another configuration? Nothing is sent or received until an engine runs again.')) return;
    try {
      await t.invoke('engine_stop');
    } catch (e) {
      window.alert(String(e));
      return;
    }
    this.info.engineStartedHere = false;
    S.connected = false;
    if (Engine.ws) Engine.ws.close();
    render();
  },

  async check(quiet) {
    const t = this.tauri();
    if (!t) return;
    this.state = 'checking';
    this.message = '';
    renderUpdate();
    render(); // the Check for updates button shows "Checking…" until the answer comes
    try {
      this.update = await t.invoke('update_check');
      this.state = this.update ? 'available' : 'none';
      if (this.update) Sounds.play('update');
      if (!this.update && quiet) this.state = 'idle';
    } catch (e) {
      this.state = quiet ? 'idle' : 'error';
      this.message = String(e);
    }
    renderUpdate();
    render();
  },

  async install() {
    this.state = 'installing';
    this.progress = null;
    renderUpdate();
    try {
      await this.tauri().invoke('update_install'); // restarts the app on success
    } catch (e) {
      this.state = 'error';
      this.message = String(e);
      renderUpdate();
    }
  },
};

function renderUpdate() {
  const box = $('#update');
  if (!box) return;
  const show = ['available', 'installing'].includes(Shell.state) || (Shell.state === 'error' && Shell.update);
  box.hidden = !show;
  if (!show) return;
  const u = Shell.update || {};
  const pct = Shell.progress && Shell.progress.total ? Math.round((100 * Shell.progress.downloaded) / Shell.progress.total) : null;
  fill(box,
    h('h2', {}, `Aether DV ${u.version} is available`),
    h('p', { class: 'muted' }, `You have ${Shell.info ? Shell.info.version : '?'}.`),
    u.notes ? h('p', { class: 'notes' }, u.notes.length > 400 ? `${u.notes.slice(0, 400)}…` : u.notes) : null,
    Shell.state === 'installing'
      ? [h('p', {}, pct == null ? 'Downloading and checking the signature…' : `Downloading… ${pct}%`),
        h('div', { class: 'bar', role: 'progressbar', 'aria-valuenow': pct || 0, 'aria-valuemin': 0, 'aria-valuemax': 100, 'aria-label': 'Update download' }, h('span', { style: `width:${pct || 0}%` }))]
      : [h('p', { class: 'faint' }, Shell.info && Shell.info.engineStartedHere
          ? 'The engine started by this app stops during the update and does not restart by itself. Install between transfers.'
          : 'Install between transfers. If you run aetherdv from this installation yourself, stop it first.'),
        Shell.state === 'error' ? h('p', { class: 'error-text', role: 'alert' }, Shell.message) : null,
        h('div', { class: 'acts' },
          h('button', { class: 'btn primary', onclick: () => Shell.install() }, 'Install and restart'),
          h('button', { class: 'btn quiet', onclick: () => { Shell.state = 'idle'; renderUpdate(); } }, 'Later'))]);
}

// ---------------------------------------------------------------- chat
function channelPorts() {
  return S.channel === 'all' || convoCall() ? S.ports : S.ports.filter((p) => p.id === S.channel);
}

function lineState(l) {
  if (l.direction !== 'out') return null;
  const port = S.ports.find((p) => p.id === l.portId);
  switch (l.txState) {
    case 'queued':
      return [h('span', { class: 'st pending' }, 'Queued'), ' ',
        h('button', {
          class: 'btn quiet', type: 'button', title: 'Take this message back before it goes out',
          onclick: () => Engine.call('chat.cancel', { portId: l.portId, id: l.id }).catch((e) => alert(e.message)),
        }, 'Cancel')];
    case 'transmitted':
      // Receipts come only from Aether DV stations with error-corrected
      // frames (ADR-0011); other chat has no delivery evidence.
      if (l.receiptAt || l.receipt === 'delivered') {
        return h('span', { class: 'st ok', title: `${l.dst} confirmed it${l.receiptAt ? ` at ${hms(l.receiptAt)}` : ''}.` }, 'Delivered');
      }
      if (l.receipt === 'waiting') {
        const left = (l.maxSends || 1) - (l.sends || 1);
        return h('span', {
          class: 'st pending',
          title: `Waiting for ${l.dst} to confirm.${left > 0 ? ` Without a confirmation it is sent again, up to ${l.maxSends} times in all.` : ''}`,
        }, l.sends > 1 ? `Sent ${l.sends} times, waiting` : 'Waiting for receipt');
      }
      if (l.receipt === 'none') {
        const n = l.sends || 1;
        return [h('span', {
          class: 'st fail',
          title: `Sent ${n === 1 ? 'once' : `${n} times`}; ${l.dst} never confirmed it. It may still have arrived.`,
        }, 'No receipt'), ' ',
        h('button', {
          class: 'btn quiet', type: 'button', title: `Send this message to ${l.dst} once more`,
          onclick: () => Engine.call('chat.resend', { id: l.id }).catch((e) => alert(e.message)),
        }, 'Send again')];
      }
      // A line to everyone is done once it is on the air: no receipt is
      // coming, so it shows as finished, not as waiting.
      if (l.dst === 'CQCQCQ') {
        return h('span', {
          class: 'st ok',
          title: `Transmitted to everyone on ${port ? port.name : l.portId}. Lines to everyone get no receipt.`,
        }, 'Transmitted');
      }
      return h('span', { class: 'st unknown', title: 'Transmitted. D-RATS chat has no delivery receipt.' }, 'Transmitted');
    case 'failed':
      return l.txReason === 'cancelled' ? h('span', { class: 'st unknown' }, 'Cancelled') : h('span', { class: 'st fail' }, 'Not sent');
    default:
      return null;
  }
}

function renderChat(main) {
  let view = $('.chat', main);
  if (!view) {
    view = buildChat();
    main.replaceChildren(view);
  }
  S.unreadChat = 0;
  if (convoCall()) S.unreadBy.delete(convoCall());
  updateChat(view);
}

// ---- chat tabs: one per radio, all traffic, and one per station pair
const convoCall = () => (S.channel.startsWith('call:') ? S.channel.slice(5) : null);

function saveChatPrefs() {
  try {
    localStorage.setItem('aether.convos', JSON.stringify(S.convos));
    localStorage.setItem('aether.cleared', JSON.stringify(S.cleared));
  } catch {
    // per-viewer convenience only
  }
}

function openConvo(call, show = true) {
  if (!call || call === S.me || call === 'CQCQCQ') return;
  if (!S.convos.includes(call)) {
    S.convos.push(call);
    saveChatPrefs();
  }
  if (show) {
    S.channel = `call:${call}`;
    S.unreadBy.delete(call);
    if (location.hash !== '#chat') location.hash = '#chat';
  }
  render();
}

function closeConvo(call) {
  S.convos = S.convos.filter((c) => c !== call);
  S.unreadBy.delete(call);
  if (S.channel === `call:${call}`) S.channel = 'all';
  saveChatPrefs();
  render();
}

function chatTabs() {
  return [
    ...S.ports.map((p) => ({ id: p.id, name: p.name, port: p })),
    { id: 'all', name: 'All traffic' },
    ...S.convos.map((c) => ({ id: `call:${c}`, name: c, call: c })),
  ];
}

async function selectTab(id) {
  S.channel = id;
  if (id.startsWith('call:')) S.unreadBy.delete(id.slice(5));
  await loadChat();
  render();
  $('#msg') && $('#msg').focus();
}

// Lines between us and one station, in either direction, on any port.
const inConvo = (l, call) => (l.src === S.me && l.dst === call) || (l.src === call && l.dst === S.me);

function clearTab() {
  S.cleared[S.channel] = Date.now();
  saveChatPrefs();
  render();
}

function buildChat() {
  const input = h('input', { id: 'msg', placeholder: 'Type a message', autocomplete: 'off' });
  const to = h('select', { 'aria-label': 'Send to', id: 'to' });
  const other = h('input', {
    id: 'to-other', 'aria-label': 'Call sign', placeholder: 'Call sign', autocomplete: 'off',
    spellcheck: 'false', maxlength: '8', size: '9', hidden: '',
  });
  const via = h('select', { 'aria-label': 'Send via', id: 'via' });
  const estimate = h('span', { class: 'estimate', id: 'estimate' });
  const err = h('span', { class: 'error-text', id: 'send-err', role: 'alert' });
  const picker = h('input', { type: 'file', id: 'file-pick', hidden: '', 'aria-hidden': 'true' });
  const send = async () => {
    const body = input.value;
    if (!body.trim()) return;
    err.textContent = '';
    try {
      const line = await Engine.call('chat.send', { portId: via.value, dst: recipient(), body });
      S.lines.set(line.id, line);
      input.value = '';
      render();
    } catch (e) {
      err.textContent = e.message;
    }
  };
  input.addEventListener('keydown', (e) => {
    if (e.key === 'Enter') {
      e.preventDefault();
      send();
    }
  });
  input.addEventListener('input', () => updateEstimate());
  via.addEventListener('change', () => updateEstimate());
  to.addEventListener('change', () => {
    S.toChoice = to.value;
    other.hidden = to.value !== OTHER;
    if (!other.hidden) other.focus();
    updateEstimate();
  });
  other.addEventListener('input', () => {
    const pos = other.selectionStart;
    other.value = other.value.toUpperCase();
    other.setSelectionRange(pos, pos);
    updateEstimate();
  });
  picker.addEventListener('change', () => {
    if (picker.files && picker.files[0]) offerFile(picker.files[0]);
    picker.value = '';
  });
  const view = h('div', { class: 'chat' }, splitter('chatSide'),
    h('section', { class: 'convo', 'aria-labelledby': 'chan-title' },
      h('div', { class: 'pane-head' }, h('h1', { id: 'chan-title' }), h('span', { id: 'chan-tag' }),
        h('span', { id: 'cleared-note', class: 'faint' }),
        h('button', { class: 'btn quiet', type: 'button', id: 'clear-tab', title: 'Clear this tab (Ctrl+L). Messages stay in the history.', onclick: clearTab }, 'Clear')),
      h('ul', { class: 'channels', id: 'channels', role: 'tablist', 'aria-label': 'Chat tabs' }),
      h('ol', { class: 'log', id: 'log', role: 'log', 'aria-live': 'polite', 'aria-label': 'Chat' }),
      h('form', { class: 'compose', 'aria-label': 'Write a chat message', onsubmit: (e) => { e.preventDefault(); send(); } },
        h('div', { class: 'compose-row' },
          h('label', {}, 'To ', to), other, h('label', {}, 'Send via ', via), err, estimate),
        h('div', { class: 'compose-input' },
          h('label', { class: 'sr', for: 'msg' }, 'Message'), input,
          h('button', { class: 'btn', type: 'button', title: 'Send a file to the station in To (or drop a file here)', onclick: () => picker.click() }, 'Send file…'),
          h('button', { class: 'btn primary', type: 'submit' }, 'Send')),
        picker)),
    h('aside', { class: 'context', 'aria-label': 'Channel context' },
      h('h2', {}, 'Heard'),
      h('ul', { class: 'stations', id: 'heard', 'aria-label': 'Heard stations. Right-click or press the menu key for actions.' }),
      h('p', { class: 'faint hint' }, 'Right-click for Ping all stations.'),
      h('h2', {}, 'Transfers in progress'), h('ul', { class: 'queue', id: 'queue' })));
  // Right-click anywhere in the Heard panel: actions for all stations, or
  // for the one under the pointer.
  $('aside', view).addEventListener('contextmenu', (e) => {
    const li = e.target.closest && e.target.closest('#heard li[data-call]');
    e.preventDefault();
    stationMenu(li ? li.dataset.call : null, e);
  });
  // Drop a file anywhere on the chat to send it.
  view.addEventListener('dragover', (e) => {
    if (e.dataTransfer && [...e.dataTransfer.types].includes('Files')) {
      e.preventDefault();
      view.classList.add('dropping');
    }
  });
  view.addEventListener('dragleave', (e) => { if (e.target === view) view.classList.remove('dropping'); });
  view.addEventListener('drop', (e) => {
    view.classList.remove('dropping');
    const f = e.dataTransfer && e.dataTransfer.files && e.dataTransfer.files[0];
    if (f) {
      e.preventDefault();
      offerFile(f);
    }
  });
  return view;
}

const OTHER = '__other';

// The chat recipient as the engine expects it.
function recipient() {
  const call = convoCall();
  if (call) return call;
  const to = $('#to');
  if (!to || to.value === '') return 'CQCQCQ';
  if (to.value === OTHER) {
    const v = ($('#to-other').value || '').trim().toUpperCase();
    return v || 'CQCQCQ';
  }
  return to.value;
}

function updateEstimate() {
  const via = $('#via');
  const est = $('#estimate');
  if (!via || !est) return;
  const port = S.ports.find((p) => p.id === via.value);
  const m = modeOf(port);
  const bytes = ($('#msg').value.length || 0) + 61;
  const bcast = recipient() === 'CQCQCQ' ? ' Broadcasts can’t be confirmed.' : '';
  est.textContent = m.rate ? `About ${(0.7 + bytes / m.rate).toFixed(1)} s on air.${bcast}` : `Internet: sent at once.${bcast}`;
  if (port && routeHeld(port)) {
    est.replaceChildren(h('span', { class: 'st pending' }, `${GATE_WORDS[port.route.gate]}: messages wait.`), ' ',
      h('button', { class: 'btn quiet', type: 'button', onclick: () => openPort(port.id) }, 'Review route'));
  } else if (port && port.route && port.route.scope === 'reflector') {
    est.textContent += ' Goes to every repeater on the linked reflector.';
  }
  if (port && port.route && port.route.notice) {
    est.append(' ', h('button', {
      class: 'btn quiet note', type: 'button', title: port.route.notice, onclick: () => openPort(port.id),
    }, 'R2 is a gateway'));
  }
}

function chatItems() {
  const call = convoCall();
  const since = S.cleared[S.channel] || 0;
  const lines = [...S.lines.values()].filter((l) => (call ? inConvo(l, call) : S.channel === 'all' || l.portId === S.channel));
  const sys = S.sys.filter((x) => (call ? x.peer === call : S.channel === 'all' || !x.portId || x.portId === S.channel));
  return [
    ...lines.map((l) => ({ at: l.at, key: l.id, l })),
    ...sys.map((x, i) => ({ at: x.at, key: `s${i}`, x })),
  ].filter((it) => it.at > since)
    .sort((a, b) => a.at - b.at || String(a.key).localeCompare(String(b.key))).slice(-400);
}

function updateChat(view) {
  const call = convoCall();
  if (call && !S.convos.includes(call)) S.channel = 'all';
  const title = $('#chan-title', view);
  const port = S.ports.find((p) => p.id === S.channel);
  title.textContent = convoCall() ? `${S.me} and ${convoCall()}` : port ? port.name : 'All traffic';
  $('#chan-tag', view).replaceChildren(port ? h('span', { class: `tag ${modeOf(port).mode}` }, `${modeOf(port).label}`) : '');
  const since = S.cleared[S.channel];
  $('#cleared-note', view).replaceChildren(...(since ? [`Cleared at ${hms(since)}. `,
    h('button', { class: 'btn quiet', type: 'button', onclick: () => { delete S.cleared[S.channel]; saveChatPrefs(); render(); } }, 'Show all')] : []));

  // tabs
  $('#channels', view).replaceChildren(...chatTabs().map((t, i) => {
    const unread = t.call ? S.unreadBy.get(t.call) || 0 : 0;
    return h('li', { class: t.call ? 'pair' : null },
      h('a', {
        href: '#chat', role: 'tab', 'aria-selected': S.channel === t.id ? 'true' : 'false', 'aria-current': S.channel === t.id ? 'true' : null,
        title: i < 9 ? `Ctrl+${i + 1}` : null,
        onclick: (e) => { e.preventDefault(); selectTab(t.id); },
      }, t.call ? h('span', { class: 'call' }, t.name) : t.name,
      t.port ? h('span', { class: `tag ${modeOf(t.port).mode}` }, modeOf(t.port).label) : null,
      unread ? h('span', { class: 'unread', 'aria-label': `${unread} unread` }, String(unread)) : null),
      t.call ? h('button', { class: 'tab-x', type: 'button', 'aria-label': `Close ${t.name}`, onclick: () => closeConvo(t.call) }, '×') : null);
  }));

  // log
  const log = $('#log', view);
  const atBottom = log.scrollHeight - log.scrollTop - log.clientHeight < 40;
  const items = chatItems();
  log.replaceChildren(...(items.length ? items.map(({ l, x }) => {
    if (x) {
      return h('li', { class: 'line sys' }, h('time', {}, hms(x.at)), h('span', { class: 'who' }, x.who),
        h('span', { class: 'body' }, x.text,
          x.link ? [' ', h('a', { href: '#messages', style: 'color:var(--text-1)', onclick: () => { S.msgSel = x.link; S.folder = 'inbox'; } }, 'Open')] : null,
          x.file ? [' ', showFileButton(x.file)] : null),
        h('span', { class: 'meta' }));
    }
    if (l.position) {
      const q = l.position;
      return h('li', { class: 'line sys' }, h('time', {}, hms(l.at)), h('span', { class: 'who' }, 'Position'),
        h('span', { class: 'body', title: l.body }, h('span', { class: 'call', style: 'color:var(--text-1)' }, q.callsign),
          ` ${fmtPos(q.lat, q.lon)}${q.comment ? `, “${q.comment}”` : ''} (${q.sourceFmt === 'dprs' ? 'DPRS' : 'NMEA'}${l.direction === 'out' ? ', sent by us' : ''})`),
        h('span', { class: 'meta' }));
    }
    const kind = l.kind === 'text' ? null : { ping_req: 'ping', ping_rsp: 'ping reply', echo_req: 'echo', echo_rsp: 'echo reply', status: 'status', raw: 'raw' }[l.kind];
    const rtt = l.kind === 'ping_rsp' && S.rtt.get(l.id);
    return h('li', { class: `line${l.direction === 'out' ? ' mine' : ''}${kind ? ' sys' : ''}` },
      h('time', { datetime: new Date(l.at).toISOString() }, hms(l.at)),
      h('span', { class: 'who call' }, l.src),
      h('span', { class: 'body' }, l.dst !== 'CQCQCQ' && !convoCall() ? h('span', { class: 'faint' }, `to ${l.dst}: `) : null, kind ? `${kind}: ` : null, l.body,
        rtt ? h('span', { class: 'faint' }, ` (${(rtt / 1000).toFixed(1)} s round trip)`) : null),
      h('span', { class: 'meta' }, lineState(l)));
  }) : [h('li', { class: 'empty' }, convoCall()
    ? `Nothing between you and ${convoCall()} yet. Messages you send here go to ${convoCall()} only.`
    : since ? 'Cleared. New messages appear here as they arrive.' : 'Nothing heard yet. Messages on this channel appear here as they arrive.')]));
  if (atBottom) log.scrollTop = log.scrollHeight;

  // compose: To is a list (Everyone first); in a station tab it's that station.
  const to = $('#to', view);
  const other = $('#to-other', view);
  const calls = [...S.stations.values()].filter((s) => s.callsign !== S.me).sort((a, b) => (b.lastHeard || 0) - (a.lastHeard || 0)).map((s) => s.callsign);
  if (convoCall()) {
    to.replaceChildren(h('option', { value: convoCall() }, convoCall()));
    to.disabled = true;
    other.hidden = true;
  } else {
    const want = S.toChoice || '';
    const keep = want && want !== OTHER && !calls.includes(want) ? [want] : [];
    to.disabled = false;
    if (document.activeElement !== to) {
      to.replaceChildren(h('option', { value: '' }, 'Everyone (CQCQCQ)'),
        ...[...keep, ...calls].map((c) => h('option', { value: c }, c)),
        h('option', { value: OTHER }, 'Other call sign…'));
      to.value = want;
    }
    other.hidden = to.value !== OTHER;
  }
  const via = $('#via', view);
  const keepVia = via.value;
  via.replaceChildren(...channelPorts().map((p) => h('option', { value: p.id }, `${p.name}, ${modeOf(p).words}`)));
  if (channelPorts().some((p) => p.id === keepVia)) via.value = keepVia;
  updateEstimate();

  // aside
  const heard = [...S.stations.values()].filter((s) => s.lastHeard && (S.channel === 'all' || convoCall() || s.portId === S.channel))
    .sort((a, b) => b.lastHeard - a.lastHeard).slice(0, 30);
  $('#heard', view).replaceChildren(...(heard.length ? heard.map((s) => {
    const p = S.ports.find((x) => x.id === s.portId);
    return h('li', {
      title: `${s.software ? `${s.software}. ` : ''}Click to open a conversation; right-click for more.`,
      tabindex: 0, 'data-call': s.callsign,
      onclick: () => openConvo(s.callsign),
      onkeydown: (e) => { if (e.key === 'Enter') openConvo(s.callsign); },
    }, h('span', { class: 'call' }, s.callsign),
    p ? h('span', { class: `tag ${modeOf(p).mode}` }, modeOf(p).label) : h('span'), h('span', { class: 'ago' }, ago(s.lastHeard)));
  }) : [h('li', { class: 'faint' }, 'No stations heard yet')]));
  const active = [...S.transfers.values()].filter((t) => !['done', 'failed', 'cancelled'].includes(t.state));
  $('#queue', view).replaceChildren(...(active.length ? active.map(transferCard) : [h('li', { class: 'faint' }, 'None')]));
}

// A transfer's state in words; the engine says "sending" for both directions.
function xferWord(t) {
  return ({ opening: 'Opening', offering: 'Offering' })[t.state] || (t.direction === 'send' ? 'Sending' : 'Receiving');
}

function transferCard(t) {
  const pctv = t.totalBytes ? Math.round((100 * t.doneBytes) / t.totalBytes) : 0;
  return h('li', {},
    h('div', { class: 'q1' }, h('span', {}, `${t.filename} ${t.direction === 'send' ? 'to' : 'from'} `, h('span', { class: 'call' }, t.peer)),
      h('span', { class: 'st pending' }, xferWord(t))),
    h('div', { class: 'bar', role: 'progressbar', 'aria-valuenow': pctv, 'aria-valuemin': 0, 'aria-valuemax': 100, 'aria-label': `${t.filename} progress` },
      h('span', { style: `width:${pctv}%` })),
    h('div', { class: 'q2' }, h('span', {}, xferStage(t)), h('span', {}, t.retries ? `${t.retries} retries` : ''),
      h('button', { class: 'btn quiet', type: 'button', onclick: () => cancelTransfer(t) }, 'Cancel')));
}

// Where a transfer is, in words. Progress counts acknowledged (or
// received) blocks of the compressed data, so a small file jumps 0 to 100.
function xferStage(t) {
  if (t.state === 'opening' || t.state === 'offering') {
    return t.direction === 'send' ? `Waiting for ${t.peer} to accept` : `Accepting from ${t.peer}`;
  }
  const n = t.blockSize ? Math.max(1, Math.ceil(t.totalBytes / t.blockSize)) : 0;
  if (!n) return `${t.totalBytes ? Math.round((100 * t.doneBytes) / t.totalBytes) : 0}% of ${kb(t.totalBytes)}`;
  const k = Math.min(n, Math.floor(t.doneBytes / t.blockSize) + (t.doneBytes >= t.totalBytes ? 1 : 0));
  const done = Math.min(k, n);
  return t.direction === 'send' ? `${done} of ${n} block${n === 1 ? '' : 's'} acknowledged` : `${done} of ${n} block${n === 1 ? '' : 's'} received`;
}

function cancelTransfer(t) {
  if (!confirm(`Cancel ${t.filename} ${t.direction === 'send' ? 'to' : 'from'} ${t.peer}?`)) return;
  Engine.call('transfers.cancel', { id: t.id }).catch((e) => alert(e.message));
}

function showFileButton(path) {
  const t = window.__TAURI__ && window.__TAURI__.core;
  if (!t) return h('span', { class: 'faint' }, path);
  return h('button', {
    class: 'btn quiet', type: 'button', title: path,
    onclick: () => t.invoke('reveal_file', { path }).catch((e) => alert(String(e))),
  }, 'Show file');
}

// ---- station actions (right-click on Heard)
function closeMenu() {
  const m = $('#ctx-menu');
  if (m) m.remove();
}

function stationMenu(call, e) {
  closeMenu();
  const via = $('#via') ? $('#via').value : (S.ports[0] && S.ports[0].id);
  const st = call && S.stations.get(call);
  const port = (st && st.portId) || via;
  const item = (label, fn) => h('button', { type: 'button', role: 'menuitem', onclick: () => { closeMenu(); fn(); } }, label);
  const items = [
    ...(call ? [
      item(`Open conversation with ${call}`, () => openConvo(call)),
      item(`Ping ${call}`, () => ping(port, call)),
      item(`Get version of ${call}`, () => askVersion(port, call)),
      item(`Send file to ${call}…`, () => { openConvo(call); setTimeout(() => $('#file-pick') && $('#file-pick').click(), 50); }),
      h('hr', { role: 'separator' }),
    ] : []),
    item('Ping all stations', () => ping(via, 'CQCQCQ')),
  ];
  const menu = h('div', { id: 'ctx-menu', class: 'ctx-menu', role: 'menu', 'aria-label': call ? `Actions for ${call}` : 'Station actions' }, ...items);
  document.body.append(menu);
  const r = menu.getBoundingClientRect();
  const x = e.clientX || (e.target.getBoundingClientRect ? e.target.getBoundingClientRect().left : 0);
  const y = e.clientY || (e.target.getBoundingClientRect ? e.target.getBoundingClientRect().bottom : 0);
  menu.style.left = `${Math.min(x, innerWidth - r.width - 8)}px`;
  menu.style.top = `${Math.min(y, innerHeight - r.height - 8)}px`;
  const buttons = [...menu.querySelectorAll('button')];
  buttons[0].focus();
  menu.addEventListener('keydown', (k) => {
    const i = buttons.indexOf(document.activeElement);
    if (k.key === 'Escape') { closeMenu(); k.preventDefault(); }
    if (k.key === 'ArrowDown') { buttons[(i + 1) % buttons.length].focus(); k.preventDefault(); }
    if (k.key === 'ArrowUp') { buttons[(i - 1 + buttons.length) % buttons.length].focus(); k.preventDefault(); }
  });
  setTimeout(() => document.addEventListener('pointerdown', (ev) => { if (!menu.contains(ev.target)) closeMenu(); }, { once: true }), 0);
}

async function ping(portId, call) {
  const p = S.ports.find((x) => x.id === portId);
  try {
    await Engine.call('stations.ping', { portId, callsign: call });
    S.pings.set(call, Date.now());
    S.sys.push({
      at: Date.now(), portId, peer: call === 'CQCQCQ' ? null : call, who: 'Ping',
      text: call === 'CQCQCQ' ? `Ping sent to all stations via ${p ? p.name : portId}. Replies appear here.` : ['Ping sent to ', h('span', { class: 'call' }, call), ` via ${p ? p.name : portId}.`],
    });
  } catch (e) {
    S.sys.push({ at: Date.now(), portId, who: 'Ping', text: `Ping not sent: ${e.message}` });
  }
  render();
}

async function askVersion(portId, call) {
  try {
    await Engine.call('stations.queryCapabilities', { portId, callsign: call });
    S.versionAsked.add(call);
    S.sys.push({ at: Date.now(), portId, peer: call, who: 'Version', text: ['Asked ', h('span', { class: 'call' }, call), ' for its version.'] });
  } catch (e) {
    S.sys.push({ at: Date.now(), portId, who: 'Version', text: `Not sent: ${e.message}` });
  }
  render();
}

// ---- sending a file from the app (picker or drop)
function fileDialog() {
  let dlg = $('#file-dialog');
  if (!dlg) {
    dlg = h('dialog', { id: 'file-dialog', class: 'sheet', 'aria-labelledby': 'file-title' });
    document.body.append(dlg);
  }
  return dlg;
}

function b64(buf) {
  const bytes = new Uint8Array(buf);
  let s = '';
  for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(s);
}

const MAX_APP_FILE = 4 << 20;

function offerFile(file) {
  const dlg = fileDialog();
  const dst = recipient();
  const via = $('#via');
  const port = S.ports.find((p) => p.id === (via && via.value));
  const m = modeOf(port);
  const close = h('button', { class: 'btn quiet', type: 'button', onclick: () => dlg.close() }, 'Cancel');
  const head = h('div', { class: 'sheet-head' }, h('h2', { id: 'file-title' }, 'Send a file'));
  if (dst === 'CQCQCQ') {
    fill(dlg, head, h('section', {}, h('p', {}, 'Files go to one station. Choose a station in To, or open its tab, then send the file again.')),
      h('div', { class: 'acts' }, close));
  } else if (!port) {
    fill(dlg, head, h('section', {}, h('p', {}, 'No port to send through.')), h('div', { class: 'acts' }, close));
  } else if (file.size > MAX_APP_FILE) {
    fill(dlg, head, h('section', {}, h('p', {}, `${file.name} is ${kb(file.size)}. The app sends files up to 4 MB.`)), h('div', { class: 'acts' }, close));
  } else {
    // Upper bound: no compression, ~25% protocol overhead, plus an over
    // each way per 4 blocks.
    const secs = m.rate ? Math.round((file.size * 1.25) / m.rate + Math.ceil(file.size / 1024) * 3) : 0;
    const long = m.rate && secs > 120;
    const err = h('p', { class: 'error-text', role: 'alert' });
    const go = h('button', {
      class: 'btn primary', type: 'button',
      onclick: async () => {
        go.disabled = true;
        go.textContent = 'Starting…';
        try {
          const content = b64(await file.arrayBuffer());
          const confirmReflector = !!(port.route && port.route.scope === 'reflector');
          const t = await Engine.call('transfers.sendData', { portId: port.id, peer: dst, name: file.name, contentBase64: content, confirmReflector });
          S.transfers.set(t.id, t);
          S.sys.push({ at: Date.now(), portId: port.id, peer: dst, who: 'File', text: [`Sending ${file.name} (${kb(file.size)}) to `, h('span', { class: 'call' }, dst), '. Progress is under Transfers in progress.'] });
          dlg.close();
          render();
        } catch (e) {
          err.textContent = e.message;
          go.disabled = false;
          go.textContent = 'Send';
        }
      },
    }, 'Send');
    fill(dlg, head,
      h('section', {},
        h('table', { class: 'kv' },
          h('tr', {}, h('th', { scope: 'row' }, 'File'), h('td', {}, file.name)),
          h('tr', {}, h('th', { scope: 'row' }, 'Size'), h('td', {}, kb(file.size))),
          h('tr', {}, h('th', { scope: 'row' }, 'To'), h('td', { class: 'call' }, dst)),
          h('tr', {}, h('th', { scope: 'row' }, 'Via'), h('td', {}, `${port.name}, ${m.words}`)),
          m.rate ? h('tr', {}, h('th', { scope: 'row' }, 'Time on air'), h('td', {}, `up to about ${secs < 90 ? `${secs} s` : `${Math.round(secs / 60)} min`}, less if it compresses`)) : null),
        long ? h('p', { class: 'note' }, 'This is a long transmission. Other stations can’t use the channel while it’s on air, and Aether DV pauses for voice.') : null,
        port.route && port.route.scope === 'reflector' ? h('p', { class: 'note' }, 'This goes to every repeater on the linked reflector.') : null,
        err),
      h('div', { class: 'acts' }, go, close));
  }
  if (!dlg.open) dlg.showModal();
}

// ---------------------------------------------------------------- messages
const MSG_STATE = {
  draft: ['unknown', 'Draft'], queued: ['pending', 'Queued'], sending: ['pending', 'Sending'],
  handed_off: ['pending', 'Handed off'], delivered: ['ok', 'Delivered'], unconfirmed: ['unknown', 'Unconfirmed'],
  failed: ['fail', 'Failed'], expired: ['fail', 'Expired'], received: ['ok', 'Received'],
};
const EVIDENCE = { arq_ack: 'acknowledged by the station', operator: 'by you', tcp_accepted: 'accepted by the server', receipt: 'receipt from the station', alp_complete: 'complete' };
// Who an event's hop is: where it came from, who stored it, or where it went.
const hopWords = (e) => (e.state === 'received' ? `from ${e.hop}` : e.state === 'delivered' ? `stored by ${e.hop}` : `to ${e.hop}`);
const firstUpper = (t) => (t ? t.charAt(0).toUpperCase() + t.slice(1) : '');
const stBadge = (state) => {
  const [c, w] = MSG_STATE[state] || ['unknown', state];
  return h('span', { class: `st ${c}` }, w);
};

async function renderMessages(main) {
  S.unreadMsg = 0;
  // Never re-render over a form being written.
  if (S.composing && $('.compose-form', main)) return;
  const list = h('section', { class: 'list', 'aria-label': 'Messages' },
    h('div', { class: 'folders' }, ...['inbox', 'outbox', 'sent', 'drafts'].map((f) =>
      h('a', { href: '#messages', 'aria-current': S.folder === f ? 'true' : null, onclick: async (e) => { e.preventDefault(); S.folder = f; S.msgSel = null; S.composing = false; await loadMessages(); render(); } },
        f[0].toUpperCase() + f.slice(1))),
    h('button', { class: 'btn', style: 'margin-left:auto', 'aria-pressed': S.relayOpen ? 'true' : 'false', onclick: () => { S.relayOpen = !S.relayOpen; S.composing = false; S.msgSel = null; render(); } }, 'Relay'),
    h('button', { class: 'btn', onclick: () => { S.composing = true; S.relayOpen = false; S.msgSel = null; render(); } }, 'New ICS-213')),
    h('ul', { class: 'items', role: 'listbox', 'aria-label': `${S.folder} messages` }, ...(S.messages.length ? S.messages.map((m) =>
      h('li', { role: 'option', tabindex: 0, 'aria-selected': S.msgSel === m.id ? 'true' : 'false', onclick: () => { S.msgSel = m.id; S.composing = false; S.relayOpen = false; render(); },
        onkeydown: (e) => { if (e.key === 'Enter') { S.msgSel = m.id; S.composing = false; S.relayOpen = false; render(); } } },
        h('div', { class: 'r1' }, h('span', { class: 'call' }, S.folder === 'inbox' ? m.src : m.dst ? dstWords(m.dst) : '(no destination)'), h('span', { class: 'faint' }, hms(m.updatedAt))),
        S.folder !== 'inbox' && m.src && m.src !== S.me ? h('div', { class: 'r2 faint' }, `Relaying for ${m.src}`) : null,
        h('div', { class: 'r2' }, m.subject || '(no subject)'),
        h('div', { class: 'r3' }, stBadge(m.state)))) : [h('li', { class: 'faint' }, 'No messages here')])));
  const doc = h('section', { class: 'doc', 'aria-label': 'Message' });
  const delivery = h('aside', { class: 'delivery', 'aria-label': 'Delivery' });
  main.replaceChildren(h('div', { class: `msgview${S.composing ? ' composing' : ''}` }, list, h('div', { class: 'msgbody' }, doc, delivery), splitter('msgList'), splitter('msgSide')));
  if (S.composing) {
    doc.replaceChildren(composeForm());
    return;
  }
  if (S.relayOpen) {
    doc.replaceChildren(h('p', { class: 'faint' }, 'Loading relay settings…'));
    relayForm().then((f) => doc.replaceChildren(f), (e) => doc.replaceChildren(h('p', { class: 'error-text' }, e.message)));
    return;
  }
  if (!S.msgSel) {
    doc.replaceChildren(h('p', { class: 'empty' }, 'Choose a message, or write a new ICS-213.'));
    return;
  }
  try {
    const [m, events] = await Promise.all([Engine.call('messages.get', { id: S.msgSel }), Engine.call('messages.events', { id: S.msgSel })]);
    const f = m.fields || {};
    const box = (label, value, span, extra) => h('div', { class: `box ${span}${extra ? ' ' + extra : ''}` }, h('span', { class: 'k' }, label), h('span', { class: 'v' }, value || ''));
    doc.replaceChildren(
      h('div', { class: 'doc-head' }, h('h1', {}, m.subject || '(no subject)'),
        h('div', { class: 'doc-actions' },
          ['draft', 'failed'].includes(m.state) ? h('button', { class: 'btn primary', onclick: () => sendMessage(m.id) }, m.state === 'failed' ? 'Retry' : 'Send') : null,
          ['queued', 'sending'].includes(m.state) ? h('button', { class: 'btn', onclick: () => cancelMessage(m.id) }, 'Cancel') : null)),
      h('p', { class: 'mid' }, `Message id ${m.mid}`),
      m.dst && m.dst.includes(';') ? h('p', { class: 'mid' }, `Route: ${m.src || S.me}, ${m.dst.split(';').join(', ')}`) : null,
      m.src && m.src !== S.me && m.folder !== 'inbox' ? h('p', { class: 'mid' }, `Relaying for ${m.src}. Its receipt goes back to the station this message came from.`) : null,
      h('div', { class: 'ics' },
        h('div', { class: 'ics-title' }, h('b', {}, 'ICS-213 General Message'), h('span', { class: 'faint' }, m.formId || '')),
        h('div', { class: 'ics-grid' },
          box('Incident', f.incident, 'c2'), box('Date', f.date, 'c2'), box('Time', f.time, 'c2', 'edge'),
          box('To', f.recip, 'c3'), box('Position', f.to_pos, 'c3', 'edge'),
          box('From', f.sender, 'c3'), box('Position', f.from_pos, 'c3', 'edge'),
          box('Subject', f.subject, 'c6', 'edge'),
          box('Message', f.message, 'c6', 'body edge'),
          f.reply ? box('Reply', f.reply, 'c6', 'body edge') : null)));
    const [c, w] = MSG_STATE[m.state] || ['unknown', m.state];
    delivery.replaceChildren(
      h('h2', {}, 'Delivery'),
      h('div', { class: 'verdict' }, h('span', { class: `st ${c}` }, w),
        h('p', {}, m.state !== 'handed_off' ? firstUpper(m.stateReason || '')
          : m.dst && m.dst.includes(';') ? `Every block was acknowledged by the relay ${m.dst.split(';')[0]}. When ${dstWords(m.dst).split(' ')[0]} stores the message, its receipt comes back through the relays and the state becomes Delivered. A D-RATS station on the route sends no receipt.`
          : 'Every block was acknowledged by the station. An Aether DV station then says it stored the message, and the state becomes Delivered. D-RATS sends no receipt, so for a D-RATS station this is the strongest evidence available.')),
      h('ol', { class: 'ladder' }, ...events.map((e) => h('li', { class: e.state === 'failed' ? 'fail' : 'done' },
        h('span', { class: 'what' }, (MSG_STATE[e.state] || [0, e.state])[1]),
        h('span', { class: 'when' }, hms(e.at)),
        h('span', { class: 'how' }, [e.portId, e.hop ? hopWords(e) : null, EVIDENCE[e.evidence]].filter(Boolean).join(' · '))))));
  } catch (e) {
    doc.replaceChildren(h('p', { class: 'error-text' }, e.message));
  }
}

async function cancelMessage(id) {
  if (!confirm('Cancel this message? It is not sent, and it moves to Failed.')) return;
  try {
    await Engine.call('messages.cancel', { id });
    await loadMessages();
  } catch (e) {
    alert(e.message);
  }
  render();
}

// "W4DOC;W4DRS" -> "W4DRS via W4DOC"
function dstWords(dst) {
  const r = String(dst).split(';').map((x) => x.trim()).filter(Boolean);
  return r.length > 1 ? `${r[r.length - 1]} via ${r.slice(0, -1).join(', ')}` : r[0] || '';
}

async function relayForm() {
  const R = await Engine.call('messages.relaySettings');
  const err = h('p', { class: 'error-text', role: 'alert' });
  const ok = h('p', { class: 'muted', role: 'status' });
  const num = (name, label, value, min, max, hint) => h('label', { class: 'c2' }, label,
    h('input', { class: 'field', type: 'number', name, value, min, max, required: true }), h('span', { class: 'faint' }, hint));
  const form = h('form', {
    class: 'compose-form', 'aria-label': 'Relay settings',
    onsubmit: async (e) => {
      e.preventDefault();
      const fd = new FormData(form);
      err.textContent = ok.textContent = '';
      try {
        await Engine.call('messages.setRelay', {
          enabled: fd.get('enabled') === 'on',
          maxRfBytes: Number(fd.get('maxRfBytes')),
          perHourRf: Number(fd.get('perHourRf')),
          holdHours: Number(fd.get('holdHours')),
        });
        ok.textContent = 'Saved.';
      } catch (ex) {
        err.textContent = ex.message;
      }
    },
  },
    h('label', { class: 'c6 check' }, h('input', { type: 'checkbox', name: 'enabled', checked: R.enabled }), ' Relay messages for other stations'),
    h('p', { class: 'c6 muted' }, `When this is on, an ICS-213 routed through this station (for example ${S.me};W4DRS, sent to ${S.me}) waits in the Outbox until its next station is heard, then goes on. With it off, such a message stays in the Inbox.`),
    num('maxRfBytes', 'Largest message on a radio port (bytes)', R.maxRfBytes, 512, 262144, 'Larger messages are relayed only over a ratflector.'),
    num('perHourRf', 'Messages per hour on radio ports', R.perHourRf, 1, 120, `${R.sentRfLastHour} sent in the last hour.`),
    num('holdHours', 'Hold for (hours)', R.holdHours, 1, 168, 'After this, a message still waiting is marked Expired.'),
    h('p', { class: 'c6 muted' }, `${R.held} ${R.held === 1 ? 'message is' : 'messages are'} waiting for the next station to be heard.`),
    h('div', { class: 'c6' }, err, ok, h('button', { class: 'btn primary', type: 'submit' }, 'Save'), ' ',
      h('button', { class: 'btn quiet', type: 'button', onclick: () => { S.relayOpen = false; render(); } }, 'Close')));
  return h('div', {}, h('div', { class: 'doc-head' }, h('h1', {}, 'Relay')), form);
}

async function sendMessage(id) {
  try {
    await Engine.call('messages.send', { id });
    S.folder = 'outbox';
    await loadMessages();
  } catch (e) {
    alert(e.message);
  }
  render();
}

function composeForm() {
  const field = (id, label, span, multiline) => h('label', { class: span }, label,
    multiline ? h('textarea', { class: 'field', name: id }) : h('input', { class: 'field', name: id }));
  const err = h('p', { class: 'error-text', role: 'alert' });
  const via = h('select', { class: 'field', name: 'port' }, h('option', { value: '' }, 'Where the station was last heard'),
    ...S.ports.map((p) => h('option', { value: p.id }, p.name)));
  const form = h('form', {
    class: 'compose-form', 'aria-label': 'New ICS-213',
    onsubmit: async (e) => {
      e.preventDefault();
      const fd = new FormData(form);
      const fields = {};
      for (const k of ['incident', 'recip', 'to_pos', 'sender', 'from_pos', 'subject', 'message']) fields[k] = fd.get(k) || '';
      const relays = String(fd.get('relay') || '').split(/[\s,;]+/).filter(Boolean);
      try {
        const m = await Engine.call('messages.createDraft', { formId: 'ICS213_US_OS', fields, dst: [...relays, fd.get('dst')].join(';') });
        await Engine.call('messages.send', { id: m.id, portId: fd.get('port') || undefined });
        S.composing = false;
        S.folder = 'outbox';
        S.msgSel = m.id;
        await loadMessages();
        render();
      } catch (ex) {
        err.textContent = ex.message;
      }
    },
  },
    h('label', { class: 'c2' }, 'Send to station (callsign)', h('input', { class: 'field', name: 'dst', required: true, autocomplete: 'off' })),
    h('label', { class: 'c2' }, 'Send via', via),
    h('label', { class: 'c2' }, 'Relay through (optional)', h('input', { class: 'field', name: 'relay', autocomplete: 'off', placeholder: 'Up to two call signs' })),
    field('incident', 'Incident', 'c2'),
    field('recip', 'To', 'c3'), field('to_pos', 'Position', 'c3'),
    field('sender', 'From', 'c3'), field('from_pos', 'Position', 'c3'),
    field('subject', 'Subject', 'c6'),
    field('message', 'Message', 'c6', true),
    h('div', { class: 'c6' }, err, h('button', { class: 'btn primary', type: 'submit' }, 'Send'), ' ',
      h('button', { class: 'btn quiet', type: 'button', onclick: () => { S.composing = false; render(); } }, 'Cancel')));
  return h('div', {}, h('div', { class: 'doc-head' }, h('h1', {}, 'New ICS-213')), form);
}

// ---------------------------------------------------------------- transfers
function renderTransfers(main) {
  const rows = [...S.transfers.values()].sort((a, b) => (a.id < b.id ? 1 : -1));
  main.replaceChildren(h('div', { class: 'xfer', style: 'grid-template-rows: 44px 1fr' },
    h('div', { class: 'pane-head' }, h('h1', {}, 'Transfers'),
      h('span', { class: 'muted' }, 'To send a file: Chat, Send file… (or drop a file on the chat).'),
      S.filesDir && window.__TAURI__ ? h('button', {
        class: 'btn', style: 'margin-left:auto', title: S.filesDir,
        onclick: () => window.__TAURI__.core.invoke('open_folder', { path: S.filesDir }).catch((e) => alert(String(e))),
      }, 'Open received files') : S.filesDir ? h('span', { class: 'faint', style: 'margin-left:auto' }, `Received files: ${S.filesDir}`) : null),
    h('div', { class: 'tablewrap' }, rows.length ? h('table', { class: 'grid' },
      h('thead', {}, h('tr', {}, ...['File', 'Direction', 'Station', 'Port', 'State', 'Progress', 'Retries', ''].map((c) => h('th', { scope: 'col' }, c)))),
      h('tbody', {}, ...rows.map((t) => {
        const p = S.ports.find((x) => x.id === t.portId);
        const pctv = t.totalBytes ? Math.round((100 * t.doneBytes) / t.totalBytes) : 0;
        const active = !['done', 'failed', 'cancelled'].includes(t.state);
        return h('tr', {},
          h('td', {}, t.filename, t.wrapWarning ? h('span', { class: 'note', title: 'Over 256 blocks: a D-RATS receiver can lose data without either side noticing (legacy defect P19).' }, ' ⚠ large') : null),
          h('td', {}, t.direction === 'send' ? 'Send' : 'Receive'),
          h('td', { class: 'call' }, t.peer),
          h('td', {}, p ? p.name : t.portId || ''),
          h('td', {}, t.state === 'done' ? (t.direction === 'send' ? xferDoneWord(t) : h('span', { class: 'st ok', title: t.stateReason || '' }, 'Received'))
            : t.state === 'failed' ? h('span', { class: 'st fail', title: t.stateReason || '' }, t.stateReason || 'Failed')
            : h('span', { class: 'st pending', title: p && p.channel && p.channel.holdsTimers ? 'Timers are paused while the channel is held' : '' },
              p && (routeHeld(p) || (p.channel && p.channel.holdsTimers)) ? `${xferWord(t)}, ${(routeHeld(p) ? GATE_WORDS[p.route.gate] : channelWords(p)).toLowerCase()}` : xferWord(t))),
          h('td', {}, h('div', { class: 'prog' }, h('div', { class: `bar ${p ? modeOf(p).mode : ''}`, role: 'progressbar', 'aria-valuenow': pctv, 'aria-valuemin': 0, 'aria-valuemax': 100, 'aria-label': `${t.filename} progress` }, h('span', { style: `width:${pctv}%` })), h('span', { class: 'num' }, `${pctv}%`))),
          h('td', { class: 'num' }, t.retries),
          h('td', {}, active ? h('button', { class: 'btn quiet', onclick: () => cancelTransfer(t) }, 'Cancel')
            : t.direction === 'receive' && t.state === 'done' && t.savedPath ? showFileButton(t.savedPath) : null));
      }))) : h('p', { class: 'empty' }, 'No transfers yet.'))));
}

// A finished send: Delivered once the station that stored it says so
// (ADR-0012), else Handed off (every block acknowledged).
function xferDoneWord(t) {
  if (t.receiptAt) {
    return h('span', { class: 'st ok', title: `Stored by ${t.receiptBy || t.peer} at ${new Date(t.receiptAt).toLocaleString()}` }, 'Delivered');
  }
  return h('span', { class: 'st ok', title: 'Every block was acknowledged. No receipt from the station yet; D-RATS stations send none.' }, 'Handed off');
}

// ---------------------------------------------------------------- route panel
// One port's route (radio UR/R1/R2 vs the scope) and channel (docs/10 §5).
function openPort(id) {
  S.portOpen = id;
  let dlg = $('#port-dialog');
  if (!dlg) {
    dlg = h('dialog', { id: 'port-dialog', class: 'sheet', 'aria-labelledby': 'port-title' });
    dlg.addEventListener('close', () => { S.portOpen = null; });
    document.body.append(dlg);
  }
  renderPort();
  if (!dlg.open) dlg.showModal();
}

function callsRow(label, have, need) {
  const shown = (v) => (v === '' ? '(blank)' : v);
  const differs = have != null && need != null && have !== need;
  return h('tr', {}, h('th', { scope: 'row' }, label),
    h('td', { class: `call${differs ? ' differs' : ''}` }, have == null ? '—' : shown(have)),
    h('td', { class: 'call' }, need == null ? '—' : shown(need)));
}

function renderPort() {
  const dlg = $('#port-dialog');
  const p = S.ports.find((x) => x.id === S.portOpen);
  if (!dlg || !p) return;
  const r = p.route || {};
  const c = p.channel || {};
  const out = h('p', { class: 'error-text', role: 'alert' });
  const call = (method, params, label) => h('button', {
    class: 'btn', type: 'button', onclick: async () => {
      out.textContent = '';
      try {
        const res = await Engine.call(method, { id: p.id, ...(params || {}) });
        if (res && res.gate) p.route = res;
        render();
      } catch (e) {
        out.textContent = e.message;
      }
    },
  }, label);
  const obs = r.observed && r.observed.calls;
  const req = r.required;
  const reach = r.scope === 'reflector'
    ? `Every repeater and hotspot linked to ${r.link ? r.link.reflector : `whatever ${r.repeater} is linked to right now`}. That can change at any time.`
    : r.scope === 'repeater'
      ? `Stations in range of ${r.repeater}. Stays local even when the repeater is linked to a reflector.`
      : 'Stations in range of this radio.';
  const route = [];
  if (r.notice) route.push(h('p', { class: 'warn' }, r.notice));
  if (r.gate === 'confirm') {
    if (r.needs && r.needs.route) {
      route.push(h('p', {}, 'This radio can’t report its call signs to Aether DV. Check them on the radio’s screen. Storing them in a memory channel used only for data keeps them from changing.'));
    }
    if (r.needs && r.needs.reflector) {
      route.push(h('p', { class: 'warn' }, `Data on this port goes to ${r.link ? `every repeater linked to ${r.link.reflector}` : `whatever ${r.repeater} is linked to`}. Keep messages short and files small.`));
    }
  } else if (r.message) {
    route.push(h('p', { class: r.gate === 'blocked' ? 'error-text' : 'warn' }, r.message));
  }
  const buttons = [];
  if (r.gate === 'confirm') {
    buttons.push(h('button', { class: 'btn primary', type: 'button', onclick: async () => {
      out.textContent = '';
      try {
        p.route = await Engine.call('ports.confirmRoute', { id: p.id });
        render();
      } catch (e) {
        out.textContent = e.message;
      }
    } }, r.needs && r.needs.route ? 'The radio matches' : 'Send to the reflector'));
  }
  if (r.civRoute) buttons.push(call('ports.verifyRoute', null, 'Check the radio again'));
  if (r.canApply && ['held'].includes(r.gate)) buttons.push(call('ports.applyRoute', { confirm: true }, 'Set the radio for this route'));
  if (r.via === 'repeater') {
    buttons.push(h('a', { class: 'btn quiet', href: '#radios', onclick: () => $('#port-dialog').close() }, 'Radio setup help'));
  }
  const src = (c.sources || []).filter((x) => x !== 'data');
  const sensing = c.sensesVoice
    ? 'Data and voice are detected from the radio (CI-V).'
    : src.includes('inferred_voice')
      ? 'Only data is detected directly. Voice is noticed only when the speaker’s radio sends position data, so pause sending during nets.'
      : 'Only data is detected. Voice is not, so pause sending during voice contacts and nets.';
  const budget = c.airBudgetMs || 0;
  const used = Math.min(c.airUsedMs || 0, budget);
  const check = S.checks.get(p.id);
  const paused = c.why === 'paused';
  // Keep keyboard focus on the same control across re-renders.
  const active = dlg.contains(document.activeElement) ? document.activeElement : null;
  const focusedId = active && active.id;
  const focused = active ? (active.getAttribute('aria-label') || active.textContent) : null;
  fill(dlg, ...[
    h('div', { class: 'sheet-head' }, h('h2', { id: 'port-title' }, p.name),
      h('span', { class: 'muted' }, SCOPE_WORDS[r.scope] || ''),
      h('button', { class: 'btn quiet', type: 'button', 'aria-label': 'Close', onclick: () => dlg.close() }, '✕')),
    h('section', {}, h('h3', {}, 'Who receives your data'), h('p', {}, reach),
      r.lastAck ? h('p', { class: 'muted' }, `Repeater last acknowledged us at ${hms(r.lastAck.at)}${r.lastAck.ber ? `, BER ${r.lastAck.ber}` : ''}.`) : null),
    r.saved ? repeaterSection(p, out) : null,
    r.via === 'repeater' ? h('section', {}, h('h3', { id: 'route-title', tabindex: -1 }, 'Route'),
      h('p', {}, h('span', { class: `st ${r.gate === 'open' ? 'ok' : r.gate === 'blocked' ? 'fail' : 'pending'}` }, GATE_WORDS[r.gate] || r.gate),
        h('span', { class: 'muted' }, r.source === 'civ' ? ' Read from the radio.' : r.source === 'operator' ? ' Confirmed by you.' : '')),
      ...route,
      obs
        ? h('table', { class: 'calls' }, h('thead', {}, h('tr', {}, h('th', {}), h('th', { scope: 'col' }, 'Radio'), h('th', { scope: 'col' }, 'Needed'))),
          h('tbody', {}, callsRow('UR', obs.ur, req && req.ur), callsRow('R1', obs.r1, req && req.r1), callsRow('R2', obs.r2, req && req.r2)))
        : req ? h('table', { class: 'calls' }, h('thead', {}, h('tr', {}, h('th', {}), h('th', { scope: 'col' }, 'Set on the radio'))),
          h('tbody', {}, ...[['UR', req.ur], ['R1', req.r1], ['R2', req.r2]].map(([k, v]) => h('tr', {}, h('th', { scope: 'row' }, k), h('td', { class: 'call' }, v === '' ? '(blank)' : v))))) : null,
      r.myCallMatches === false ? h('p', { class: 'warn' }, `The radio’s MY call is ${r.myCall}; this station is ${S.me}.`) : null,
      h('div', { class: 'sheet-actions' }, ...buttons)) : null,
    h('section', {}, h('h3', {}, 'Channel'),
      h('p', {}, channelWords(p) || 'Clear', c.queued ? h('span', { class: 'muted' }, `, ${c.queued} waiting`) : null),
      h('p', { class: 'muted' }, sensing),
      budget ? h('div', { class: 'meter' }, h('div', { class: 'bar', role: 'meter', 'aria-valuenow': Math.round(used / 1000), 'aria-valuemin': 0, 'aria-valuemax': Math.round(budget / 1000), 'aria-label': 'Air time used' },
        h('span', { style: `width:${Math.round((100 * used) / budget)}%` })),
        h('span', { class: 'muted' }, `${Math.round(used / 1000)} of ${Math.round(budget / 1000)} s air time used in the last 10 minutes`)) : null,
      h('div', { class: 'sheet-actions' },
        paused ? call('ports.resume', null, 'Resume sending') : call('ports.pause', null, 'Pause sending'),
        paused ? null : call('ports.pause', { minutes: 30 }, 'Pause for 30 minutes'))),
    p.link ? linkSection(p, out) : null,
    p.chatSends != null ? chatSendsSection(p, out) : null,
    p.pieceBytes ? pieceSection(p, out) : null,
    r.via === 'repeater' && r.civRoute ? h('section', {}, h('h3', {}, 'Repeater access'),
      h('p', { class: 'muted' }, 'Sends one short check and reads the repeater’s acknowledgement.'),
      check ? h('p', {}, check.ok
        ? h('span', { class: 'st ok' }, `Acknowledged${check.ber ? `, BER ${check.ber}` : ''}${check.link ? `, linked to ${check.link}` : ', not linked'}`)
        : h('span', { class: 'st fail' }, check.message)) : null,
      h('div', { class: 'sheet-actions' }, call('diag.repeaterCheck', null, 'Check access'))) : null,
    out].filter(Boolean));
  const byId = focusedId ? dlg.querySelector(`#${CSS.escape(focusedId)}`) : null;
  if (byId) {
    byId.focus();
  } else if (focused) {
    const again = [...dlg.querySelectorAll('button, a')].find((b) => (b.getAttribute('aria-label') || b.textContent) === focused);
    if (again) again.focus();
  }
}

// Saved repeaters (docs/10 §4.12): the app changes only where Aether DV
// expects the radio to be; the operator tunes the radio to match.
const RPT_SCOPE_WORDS = { repeater: 'This repeater only', reflector: 'Linked reflector' };
const rptDraft = { repeater: '', scope: 'repeater', name: '' }; // survives re-renders

function repeaterSection(p, out) {
  const sv = p.route.saved;
  const act = (method, f, after, focus) => async () => {
    out.textContent = '';
    try {
      const res = await Engine.call(method, { id: p.id, repeater: f.repeater, scope: f.scope, ...(f.name ? { name: f.name } : {}) });
      if (res && res.gate) p.route = res;
      if (after) after();
      render();
      // The button that was used is gone: move to what happens next.
      const next = focus && $(focus);
      if (next) next.focus();
    } catch (e) {
      out.textContent = e.message;
    }
  };
  const label = (f) => `${f.repeater}, ${RPT_SCOPE_WORDS[f.scope].toLowerCase()}`;
  const rows = sv.favorites.map((f) => h('li', { class: `rpt${f.current ? ' current' : ''}` },
    h('span', { class: 'call' }, f.repeater),
    h('span', {}, RPT_SCOPE_WORDS[f.scope]),
    f.name ? h('span', { class: 'muted' }, f.name) : null,
    f.configFile ? h('span', { class: 'muted' }, 'Configuration file') : null,
    h('span', { class: 'rpt-actions' },
      f.current
        ? h('span', { class: 'st ok' }, 'In use')
        : [h('button', { class: 'btn', type: 'button', 'aria-label': `Use ${label(f)}`, onclick: act('ports.useRepeater', f, null, '#route-title') }, 'Use'),
          h('button', { class: 'btn quiet', type: 'button', 'aria-label': `Remove ${label(f)}`, onclick: act('ports.removeRepeater', f, null, '#rpt-title') }, 'Remove')])));
  const call = h('input', {
    id: 'rpt-call', class: 'field call', type: 'text', placeholder: 'W4DOC B', autocomplete: 'off', spellcheck: 'false',
    value: rptDraft.repeater, oninput: (e) => { rptDraft.repeater = e.target.value; },
  });
  const scope = h('select', { id: 'rpt-scope', onchange: (e) => { rptDraft.scope = e.target.value; } },
    ...Object.entries(RPT_SCOPE_WORDS).map(([v, t]) => h('option', { value: v }, t)));
  scope.value = rptDraft.scope;
  const name = h('input', {
    id: 'rpt-name', class: 'field', type: 'text', maxlength: 32, placeholder: 'Optional', autocomplete: 'off',
    value: rptDraft.name, oninput: (e) => { rptDraft.name = e.target.value; },
  });
  const clear = () => { rptDraft.repeater = ''; rptDraft.name = ''; };
  const form = h('form', {
    class: 'rpt-add', onsubmit: (e) => {
      e.preventDefault();
      act('ports.saveRepeater', { repeater: rptDraft.repeater, scope: rptDraft.scope, name: rptDraft.name.trim() }, clear)();
    },
  },
  h('label', { for: 'rpt-call' }, 'Call sign and module'), call,
  h('label', { for: 'rpt-scope' }, 'Sends to'), scope,
  h('label', { for: 'rpt-name' }, 'Name'), name,
  h('div', { class: 'sheet-actions' }, h('button', { class: 'btn', type: 'submit' }, 'Save repeater')));
  return h('section', { 'aria-labelledby': 'rpt-title' }, h('h3', { id: 'rpt-title', tabindex: -1 }, 'Repeater'),
    h('p', { class: 'muted' }, 'Choosing a repeater here changes where Aether DV expects the radio to be. Then tune the radio to the same repeater: sending waits until the route matches.'),
    sv.chosenInApp ? h('p', { class: 'muted' }, `Chosen in the app. The configuration file says ${sv.configRoute.repeater}; the app’s choice is kept until the file changes.`) : null,
    h('ul', { class: 'rpt-list', 'aria-label': 'Saved repeaters' }, ...rows),
    h('h3', {}, 'Add a repeater'), form);
}

// Bytes per transmission on DV slow data: the radio holds about one
// transmission's worth. 180 always went out whole on the bench; 220 lets the
// acknowledgement ride with a block (fewer transmissions) but is unproven.
const PIECE_CHOICES = [
  [180, '180 bytes (tested)'],
  [220, '220 bytes (fewer transmissions, test first)'],
];
const pieceKey = (id) => `aether.pieceBytes.${id}`;

// The fixed choices, plus the configuration file's value and the current one
// when they are other sizes, so the file's value can always be chosen again.
function pieceChoices(p) {
  const out = [...PIECE_CHOICES];
  const add = (n, label) => { if (n && !out.some(([m]) => m === n)) out.push([n, label]); };
  add(p.pieceBytesConfig, `${p.pieceBytesConfig} bytes (from the configuration file)`);
  add(p.pieceBytes, `${p.pieceBytes} bytes`);
  return out.map(([n, label]) => [n, n === p.pieceBytesConfig && !label.includes('configuration') ? `${label}, as in the configuration file` : label]);
}

function pieceSection(p, out) {
  const sel = h('select', {
    id: 'piece-bytes', 'aria-describedby': 'piece-help',
    onchange: () => setPieceBytes(p.id, Number(sel.value)).catch((e) => { out.textContent = e.message; }),
  }, ...pieceChoices(p).map(([n, label]) => h('option', { value: n }, label)));
  sel.value = String(p.pieceBytes);
  return h('section', {}, h('h3', {}, 'Transmission size'),
    h('label', { class: 'muted' }, 'Bytes per transmission ', sel),
    h('p', { class: 'muted', id: 'piece-help' }, 'The radio keeps about one transmission’s worth of data. If it drops bytes at a larger size, blocks are resent (you’ll see retries), but files are never damaged.'));
}

async function setPieceBytes(id, bytes) {
  const r = await Engine.call('ports.setPieceBytes', { id, bytes });
  const p = S.ports.find((x) => x.id === id);
  if (p) p.pieceBytes = r.pieceBytes;
  // Remembered with the file's value at the time: if the file changes, the
  // file wins (restorePieceBytes).
  try { localStorage.setItem(pieceKey(id), JSON.stringify({ bytes, config: p ? p.pieceBytesConfig : null })); } catch { /* per-computer convenience */ }
  render();
}

// This computer's choice for a port, if it still applies: it was made
// against the configuration file's current value. A choice saved by 0.3.13
// or earlier (a bare number) counts as made against the default, 180.
function rememberedPieceBytes(p) {
  let raw = null;
  try { raw = localStorage.getItem(pieceKey(p.id)); } catch { return null; }
  if (!raw) return null;
  let saved;
  try { saved = JSON.parse(raw); } catch { return null; }
  if (typeof saved === 'number') saved = { bytes: saved, config: 180 };
  if (!saved || !saved.bytes) return null;
  if (saved.config !== p.pieceBytesConfig) {
    try { localStorage.removeItem(pieceKey(p.id)); } catch { /* none */ }
    return null;
  }
  return saved.bytes;
}

// Reapply this computer's choice after connecting (the engine starts from
// its configuration), unless the configuration file's value has changed.
async function restorePieceBytes() {
  for (const p of S.ports.filter((x) => x.pieceBytes)) {
    const want = rememberedPieceBytes(p);
    if (want && want !== p.pieceBytes) await setPieceBytes(p.id, want).catch(() => {});
  }
}

// Error-correcting frames (ADR 0010) get through a marginal path, but only
// Aether DV reads them. D-RATS compatible mode sends plain D-RATS frames.
// Both kinds are always received.
const linkKey = (id) => `aether.link.${id}`;

function linkSection(p, out) {
  const box = h('input', {
    type: 'checkbox', role: 'switch', id: 'link-drats', 'aria-describedby': 'link-help',
    onchange: () => setLink(p.id, box.checked ? 'drats' : 'ecc').catch((e) => { out.textContent = e.message; }),
  });
  box.checked = p.link === 'drats';
  return h('section', {}, h('h3', {}, 'Frame format'),
    h('label', {}, box, ' D-RATS compatible mode'),
    h('p', { class: 'muted', id: 'link-help' }, p.link === 'drats'
      ? 'Sending plain D-RATS frames: any D-RATS station can read them, but one wrong bit loses a frame.'
      : 'Sending error-corrected frames: they get through a weak or noisy path and take about five times the air time. Only Aether DV stations can read them. Turn on D-RATS compatible mode to reach D-RATS stations.'));
}

async function setLink(id, mode) {
  const r = await Engine.call('ports.setLink', { id, mode });
  const p = S.ports.find((x) => x.id === id);
  if (p) p.link = r.link;
  try { localStorage.setItem(linkKey(id), mode); } catch { /* per-computer convenience */ }
  render();
}

async function restoreLink() {
  for (const p of S.ports.filter((x) => x.link)) {
    let want = null;
    try { want = localStorage.getItem(linkKey(p.id)); } catch { /* none */ }
    if ((want === 'ecc' || want === 'drats') && want !== p.link) await setLink(p.id, want).catch(() => {});
  }
}

// Receipts for chat lines to one station (ADR-0011). Each line that asks
// for one costs the other station a short transmission, so a busy net may
// want them off. Only error-corrected frames ask; D-RATS chat never does.
const SENDS_CHOICES = [
  [0, 'Off'],
  [1, 'Receipt, 1 send'],
  [2, 'Receipt, up to 2 sends'],
  [3, 'Receipt, up to 3 sends'],
];
const chatSendsKey = (id) => `aether.chatsends.${id}`;

function chatSendsSection(p, out) {
  const sel = h('select', {
    id: 'chat-sends', 'aria-describedby': 'chat-sends-help',
    onchange: () => setChatSends(p.id, Number(sel.value)).catch((e) => { out.textContent = e.message; }),
  }, ...SENDS_CHOICES.map(([n, label]) => h('option', { value: n }, label)));
  sel.value = String(p.chatSends);
  const help = p.link === 'drats'
    ? 'D-RATS chat has no receipts. This applies when D-RATS compatible mode is off.'
    : p.chatSends === 0
      ? 'Chat lines ask for no receipt and are sent once. Use this on a busy net.'
      : `A chat line to one station asks for a receipt. Without one it is sent ${p.chatSends === 1 ? 'only once; you can send it again' : `up to ${p.chatSends} times in all`}. Each receipt is a short transmission from the other station.`;
  return h('section', {}, h('h3', {}, 'Chat delivery check'),
    h('label', { class: 'muted' }, 'Delivery check ', sel),
    h('p', { class: 'muted', id: 'chat-sends-help' }, help));
}

async function setChatSends(id, sends) {
  const r = await Engine.call('ports.setChatSends', { id, sends });
  const p = S.ports.find((x) => x.id === id);
  if (p) p.chatSends = r.chatSends;
  try { localStorage.setItem(chatSendsKey(id), String(sends)); } catch { /* per-computer convenience */ }
  render();
}

async function restoreChatSends() {
  for (const p of S.ports.filter((x) => x.chatSends != null)) {
    let want = null;
    try { want = localStorage.getItem(chatSendsKey(p.id)); } catch { /* none */ }
    const n = want === null ? NaN : Number(want);
    if (Number.isInteger(n) && n >= 0 && n <= 3 && n !== p.chatSends) await setChatSends(p.id, n).catch(() => {});
  }
}

// ---------------------------------------------------------------- stations
// Positions arrive only when a station sends one (Send my position, or a
// radio passing on D-PRS it heard). Ours is the live GPS fix ([gps]) when
// fresh, else [position].
const FIX_FRESH_MS = 120000;
const gpsFresh = () => !!(S.gps && S.gps.fix && Date.now() - S.gps.fix.at <= FIX_FRESH_MS);

function gpsWords() {
  const g = S.gps;
  if (!g) return null;
  if (g.state === 'fix' && gpsFresh()) return `GPS ${fmtPos(g.fix.lat, g.fix.lon)}`;
  if (g.state === 'down') return `GPS: ${g.why}`;
  if (g.state === 'waiting') return 'GPS: waiting for the phone';
  return `GPS: no fix${g.why ? ` (${g.why})` : ''}`;
}

function positionControls() {
  if (!S.ownPosition && !S.gps) {
    return h('span', { style: 'margin-left:auto; display:flex; gap:var(--s4); align-items:center' },
      h('span', { class: 'muted' }, 'No position set up yet.'),
      h('a', { class: 'btn', href: '#position' }, 'Set up my position'));
  }
  const ports = S.ports.filter((p) => ['serial', 'ratflector', 'packet', 'rpmi'].includes(p.kind));
  const via = h('select', { class: 'field', 'aria-label': 'Port for your position' },
    ...ports.map((p) => h('option', { value: p.id }, p.name)));
  const note = h('span', { class: 'muted', role: 'status' }, S.posNote);
  const live = gpsFresh();
  const mine = live ? S.gps.fix : S.ownPosition;
  const btn = h('button', {
    class: 'btn',
    disabled: !mine,
    title: mine
      ? `Sends ${fmtPos(mine.lat, mine.lon)} (${live ? 'live GPS' : 'from [position]'}) to everyone as D-PRS`
      : 'No GPS fix and no [position] to send',
    onclick: async () => {
      btn.disabled = true;
      try {
        const r = await Engine.call('stations.sendPosition', { portId: via.value });
        S.posNote = `Sent ${r.source === 'gps' ? 'the GPS position' : 'your position'} to everyone on ${via.value} at ${hms(Date.now())}.`;
      } catch (e) {
        S.posNote = e.message;
      } finally {
        btn.disabled = false;
        note.textContent = S.posNote;
      }
    },
  }, 'Send my position');
  return h('span', { style: 'margin-left:auto; display:flex; gap:var(--s4); align-items:center; min-width:0' },
    note,
    ports.length > 1 ? via : null, btn);
}

// What to set in GPS2IP when the phone sends to this computer
// ([gps] listen, udp or websocket); '' otherwise.
function gpsSendTo() {
  const i = S.gps && S.gps.inbound;
  if (!i) return '';
  if (i.group) return `In GPS2IP choose UDP Push - Multicast, group ${i.group}, port ${i.port}.`;
  const hosts = i.here.length ? i.here : ["this computer's address"];
  if (i.proto === 'websocket') {
    return `In GPS2IP choose WebSocket, server ${hosts.map((a) => `ws://${a}:${i.port}/`).join(' or ')}.`;
  }
  return `In GPS2IP choose ${i.proto === 'tcp' ? 'TCP Client' : 'UDP Client'}, address ${hosts.join(' or ')}, port ${i.port}.`;
}

// Maidenhead grid locator, 6 characters (EM73tr).
function gridSquare(lat, lon) {
  const x = Math.min(Math.max(lon + 180, 0), 359.99999);
  const y = Math.min(Math.max(lat + 90, 0), 179.99999);
  const up = 'ABCDEFGHIJKLMNOPQR';
  const lo = 'abcdefghijklmnopqrstuvwx';
  return up[Math.floor(x / 20)] + up[Math.floor(y / 10)] +
    Math.floor((x % 20) / 2) + Math.floor(y % 10) +
    lo[Math.floor((x % 2) * 12)] + lo[Math.floor((y % 1) * 24)];
}

const COMPASS = ['N', 'NNE', 'NE', 'ENE', 'E', 'ESE', 'SE', 'SSE', 'S', 'SSW', 'SW', 'WSW', 'W', 'WNW', 'NW', 'NNW'];

// Coordinates to about a metre.
function fmtPosFine(lat, lon) {
  return `${Math.abs(lat).toFixed(5)} ${lat >= 0 ? 'N' : 'S'}, ${Math.abs(lon).toFixed(5)} ${lon >= 0 ? 'E' : 'W'}`;
}

// "12 s ago" that the clock below keeps current without a re-render.
function agoSpan(at) {
  return h('span', { 'data-ago': at }, `${ago(at)} ago`);
}

// This station's position: the live GPS fix, or [position]; where it came
// from, how old it is, and when we last sent it.
function myPosition() {
  const g = S.gps;
  if (!g && !S.ownPosition) return null;
  const live = gpsFresh();
  const f = g && g.fix;
  const p = live ? f : (S.ownPosition || f);
  const fromConfig = !live && !!S.ownPosition;
  const items = [];
  const item = (label, ...value) => items.push(h('div', { class: 'mypos-item' },
    h('dt', {}, label), h('dd', {}, ...value)));
  if (p) {
    item('Position', h('span', { class: live || fromConfig ? '' : 'stale' }, fmtPosFine(p.lat, p.lon)));
    item('Grid', gridSquare(p.lat, p.lon));
  } else {
    item('Position', 'No GPS fix yet');
  }
  if (live) {
    if (f.altM != null) item('Altitude', `${Math.round(f.altM)} m (${Math.round(f.altM * 3.28084)} ft)`);
    if (f.speedKmh != null) item('Speed', `${Math.round(f.speedKmh)} km/h (${Math.round(f.speedKmh / 1.609344)} mph)`);
    if (f.courseDeg != null && f.speedKmh != null && f.speedKmh >= 2) {
      item('Course', `${Math.round(f.courseDeg)}° ${COMPASS[Math.round(f.courseDeg / 22.5) % 16]}`);
    }
  }
  if (live) {
    // A fix under 2 minutes old is still sent after the link drops.
    const now = g.state === 'fix' ? '' : `; now ${gpsWords().replace(/^GPS: /, '')}`;
    item('Source', 'GPS fix ', agoSpan(f.at), g.device ? ` (${g.device})` : '', now);
  } else if (g) {
    const state = gpsWords().replace(/^GPS: /, '');
    item('Source', fromConfig ? `Fixed position, because the GPS has ${f ? 'no fix now' : 'no fix'} (${state})` : `GPS: ${state}`);
    if (f && !fromConfig) item('Last fix', agoSpan(f.at));
  } else {
    item('Source', 'Fixed position');
  }
  const sent = S.positions.get(S.me);
  item('Last sent', sent ? h('span', {}, `${hms(sent.receivedAt)} (`, agoSpan(sent.receivedAt), ')') : 'Not sent yet');
  if (g && g.beaconMin) item('Automatic', `every ${g.beaconMin} min after moving 200 m`);
  const hint = !live && gpsSendTo();
  const down = g && !live && g.state === 'down';
  return h('section', { class: 'mypos', 'aria-label': 'My position' },
    h('div', { class: 'mypos-head' }, h('h2', {}, `${S.me} (this station)`),
      S.view !== 'position' ? h('a', { class: 'btn quiet', href: '#position' }, 'Change settings') : null),
    h('dl', {}, ...items),
    down ? h('p', { class: 'error-text' }, g.why) : null,
    hint ? h('p', { class: 'muted' }, hint) : null);
}

// The position at the foot of the section list, on every view.
function renderRailPos() {
  const el = $('#rail-pos');
  if (!el) return;
  const g = S.gps;
  const live = gpsFresh();
  const p = live ? g.fix : S.ownPosition;
  if (!S.connected || (!g && !S.ownPosition)) {
    el.hidden = true;
    return;
  }
  el.hidden = false;
  const what = live ? 'GPS' : g ? (g.state === 'down' ? 'GPS down' : 'GPS: no fix') : 'Fixed position';
  el.replaceChildren(...[
    h('span', { class: live && g.state === 'fix' ? 'rail-pos-head live' : 'rail-pos-head' }, what, live ? h('span', {}, ' ', agoSpan(g.fix.at)) : null),
    p && h('span', {}, fmtPos(p.lat, p.lon)),
    p && h('span', {}, gridSquare(p.lat, p.lon)),
  ].filter(Boolean));
  el.title = p ? `${fmtPosFine(p.lat, p.lon)}${live && g.device ? ` from ${g.device}` : ''}` : (g ? g.why : '');
}

// Keep "ago" current, and redraw when a fix goes stale.
let lastFresh = false;
setInterval(() => {
  for (const e of document.querySelectorAll('[data-ago]')) e.textContent = `${ago(+e.dataset.ago)} ago`;
  const fresh = gpsFresh();
  if (fresh !== lastFresh) {
    lastFresh = fresh;
    render();
  }
}, 1000);

function renderStations(main) {
  const rows = [...S.stations.values()].sort((a, b) => (b.lastHeard || 0) - (a.lastHeard || 0));
  main.replaceChildren(h('div', { class: 'xfer', style: 'grid-template-rows: 44px auto 1fr' },
    h('div', { class: 'pane-head' }, h('h1', {}, 'Stations'), positionControls()),
    myPosition() || h('div'),
    h('div', { class: 'tablewrap' }, rows.length ? h('table', { class: 'grid' },
      h('thead', {}, h('tr', {}, ...['Callsign', 'Last heard', 'Software', 'Position', 'Comment'].map((c) => h('th', { scope: 'col' }, c)))),
      h('tbody', {}, ...rows.map((s) => {
        const pos = S.positions.get(s.callsign);
        return h('tr', {}, h('td', { class: 'call' }, s.callsign), h('td', {}, s.lastHeard ? `${ago(s.lastHeard)} ago` : ''),
          h('td', {}, s.software || ''), h('td', {}, pos ? fmtPos(pos.lat, pos.lon) : ''), h('td', {}, pos ? pos.comment || '' : ''));
      }))) : h('p', { class: 'empty' }, 'No stations heard yet.'))));
}

// ---------------------------------------------------------------- position
// Where this station's position comes from, set in the app. The engine
// keeps these settings instead of the configuration file's [gps] and
// [position] until those sections change in the file.

const GPS2IP_METHODS = [
  ['socket', 'Socket (recommended)'],
  ['tcpclient', 'TCP Client'],
  ['udp', 'UDP Client'],
  ['multicast', 'UDP Push - Multicast'],
  ['taip', 'TAIP UDP Server'],
  ['websocket', 'WebSocket'],
];

const SYMBOLS = [
  ['/>', 'Car'], ['/k', 'Pickup truck'], ['/v', 'Van'], ['/j', 'Jeep'], ['/R', 'Recreational vehicle'],
  ['/u', 'Truck (18-wheeler)'], ['/U', 'Bus'], ['/b', 'Bicycle'], ['/[', 'Person on foot'],
  ['/-', 'House'], ['/y', 'House with antenna'], ['/o', 'Emergency operations centre'],
  ['/a', 'Ambulance'], ['/f', 'Fire truck'], ['/Y', 'Sailboat'], ['/s', 'Power boat'],
];

const AUTO_MIN = [0, 2, 5, 10, 15, 30, 60];
const HOTSPOT_PHONE = '172.20.10.1';

let PosForm = null; // { D, dirty, el, status, error, busy }

async function loadPosSettings() {
  S.posLoading = true;
  try {
    S.posSettings = await Engine.call('position.settings', {});
    S.posError = '';
  } catch (e) {
    S.posError = e.message;
  } finally {
    S.posLoading = false;
    render();
  }
}

// A port number from a [gps] listen/udp/websocket value: 11123, "11123"
// or "address:port".
function portOf(v, dflt) {
  if (v == null) return dflt;
  const m = String(v).match(/(\d+)\s*$/);
  return m ? Number(m[1]) : dflt;
}

// The form's draft from the settings in use.
function posDraft(st) {
  const g = st.gps;
  const p = st.position;
  const D = {
    src: 'none', serial: '', baud: 4800, method: 'socket', phone: HOTSPOT_PHONE, port: 11123, group: '',
    fixed: !!p, lat: p ? String(p.lat) : '', lon: p ? String(p.lon) : '',
    symbol: (g && g.symbol) || (p && p.symbol) || '/>',
    comment: (g && g.comment) || (p && p.comment !== 'Aether DV' ? p.comment : '') || '',
    auto: (g && g.beacon_min) || 0,
    autoPort: (g && g.port) || '',
  };
  if (!g) {
    if (p && !(p.symbol)) D.symbol = '/-';
    return D;
  }
  if (g.serial) Object.assign(D, { src: 'serial', serial: g.serial, baud: g.baud || 4800 });
  else if (g.tcp) {
    const i = g.tcp.lastIndexOf(':');
    Object.assign(D, { src: 'phone', method: 'socket', phone: g.tcp.slice(0, i), port: Number(g.tcp.slice(i + 1)) });
  } else if (g.listen != null) Object.assign(D, { src: 'phone', method: 'tcpclient', port: portOf(g.listen, 11123) });
  else if (g.websocket != null) Object.assign(D, { src: 'phone', method: 'websocket', port: portOf(g.websocket, 11124) });
  else if (g.udp != null) Object.assign(D, { src: 'phone', method: g.group ? 'multicast' : 'udp', port: portOf(g.udp, 11123), group: g.group || '' });
  return D;
}

// The settings to send to the engine, or an error in words.
function posFromDraft(D, ports) {
  const num = (v) => Number(String(v).trim().replace(',', '.'));
  let position = null;
  if (D.fixed) {
    const lat = num(D.lat);
    const lon = num(D.lon);
    if (String(D.lat).trim() === '' || !(lat >= -90 && lat <= 90)) return { error: 'Latitude must be a number from -90 to 90, such as 33.749 (south is negative).' };
    if (String(D.lon).trim() === '' || !(lon >= -180 && lon <= 180)) return { error: 'Longitude must be a number from -180 to 180, such as -84.388 (west is negative).' };
    position = { lat, lon, symbol: D.symbol, comment: D.comment.trim() || null };
  }
  let gps = null;
  if (D.src === 'serial') {
    if (!D.serial.trim()) return { error: 'Choose the GPS receiver\'s serial port.' };
    gps = { serial: D.serial.trim(), baud: Number(D.baud) };
  } else if (D.src === 'phone') {
    const port = Number(D.port);
    if (!(port >= 1 && port <= 65535)) return { error: 'The port must be a number from 1 to 65535, as GPS2IP shows it.' };
    if (D.method === 'socket') {
      if (!D.phone.trim()) return { error: 'Enter the phone\'s address, as GPS2IP shows it.' };
      gps = { tcp: `${D.phone.trim()}:${port}` };
    } else if (D.method === 'tcpclient') gps = { listen: port };
    else if (D.method === 'websocket') gps = { websocket: port };
    else if (D.method === 'multicast') {
      if (!/^\s*2(2[4-9]|3\d)\.\d+\.\d+\.\d+\s*$/.test(D.group)) return { error: 'Enter the multicast group GPS2IP shows, such as 239.255.1.1.' };
      gps = { udp: port, group: D.group.trim() };
    } else gps = { udp: port };
  }
  if (gps) {
    gps.symbol = D.symbol;
    gps.comment = D.comment.trim() || null;
    if (Number(D.auto) > 0) {
      gps.beacon_min = Number(D.auto);
      if (ports.length > 1) {
        if (!D.autoPort) return { error: 'Choose the port for automatic sending.' };
        gps.port = D.autoPort;
      }
    }
  }
  return { gps, position };
}

// What to set in GPS2IP for the chosen method, with this computer's
// addresses where the phone sends to us.
function gps2ipSteps(D, here) {
  const addr = here.length ? here.join(' or ') : "this computer's address";
  const net = 'Under Network selection, choose Hotspot when this computer is on the iPhone\'s hotspot, or Wifi IP when both are on the same Wi-Fi.';
  switch (D.method) {
    case 'socket':
      return [`In GPS2IP, choose Socket and set its port to ${D.port}. ${net}`,
        `On the iPhone's hotspot the phone is always ${HOTSPOT_PHONE}. On a shared Wi-Fi, enter the address GPS2IP shows.`];
    case 'tcpclient':
      return [`In GPS2IP, choose TCP Client. In its settings, enter address ${addr} and port ${D.port}. ${net}`];
    case 'udp':
      return [`In GPS2IP, choose UDP Client. In its settings, enter address ${addr} and port ${D.port}. ${net}`];
    case 'taip':
      return [`In GPS2IP, choose TAIP UDP Server. In its settings, enter address ${addr} and port ${D.port}. TAIP reports carry no altitude. ${net}`];
    case 'multicast':
      return [`In GPS2IP, choose UDP Push - Multicast, and enter here the group and port its settings show. ${net}`];
    case 'websocket':
      return [`In GPS2IP, choose WebSocket and enter the server ${here.length ? here.map((a) => `ws://${a}:${D.port}/`).join(' or ') : `ws://this computer's address:${D.port}/`}. ${net}`];
    default:
      return [];
  }
}

function renderPosition(main) {
  const st = S.posSettings;
  if (!st || !st.serialPorts) {
    if (!S.posLoading && !S.posError) loadPosSettings();
    main.replaceChildren(h('div', { class: 'doc' }, h('div', { class: 'doc-head' }, h('h1', {}, 'My position')),
      S.posError ? h('p', { class: 'error-text' }, S.posError) : h('p', { class: 'muted' }, 'Loading…')));
    return;
  }
  if (PosForm && main.contains(PosForm.el)) {
    // Only the live status changes; the form keeps what is being typed.
    PosForm.status.replaceChildren(myPosition() || h('p', { class: 'muted' }, 'No position set up yet.'));
    return;
  }
  PosForm = { D: posDraft(st), dirty: false, error: '', busy: false };
  PosForm.status = h('div', { class: 'pos-status' }, myPosition() || h('p', { class: 'muted' }, 'No position set up yet.'));
  const saved = S.posSaved && Date.now() - S.posSaved < 5000;
  S.posSaved = 0;
  PosForm.body = h('div', { class: 'posform' });
  PosForm.el = h('div', { class: 'doc posview' },
    h('div', { class: 'doc-head' }, h('h1', {}, 'My position'),
      saved ? h('span', { class: 'ok-text', role: 'status' }, 'Saved. The engine uses these settings now.') : null),
    PosForm.status, PosForm.body);
  drawPosForm();
  main.replaceChildren(PosForm.el);
  main.scrollTop = 0;
}

// Builds the form from the draft; keeps focus on the same control.
function drawPosForm() {
  const F = PosForm;
  const D = F.D;
  const st = S.posSettings;
  const focusId = document.activeElement && document.activeElement.id;
  const set = (k, redraw) => (e) => {
    D[k] = e.target.type === 'checkbox' ? e.target.checked : e.target.value;
    F.dirty = true;
    F.error = '';
    if (redraw) drawPosForm();
  };
  const field = (id, label, control, hint) => h('div', { class: 'prow' },
    h('label', { for: id }, label), h('div', { class: 'pctl' }, control, hint ? h('p', { class: 'muted hint' }, hint) : null));
  const input = (id, k, attrs = {}) => h('input', { class: 'field', id, value: D[k], oninput: set(k), ...attrs });
  const select = (id, k, opts, redraw) => h('select', { class: 'field', id, onchange: set(k, redraw) },
    ...opts.map(([v, l]) => h('option', { value: v, selected: String(D[k]) === String(v) ? true : null }, l)));

  const here = st.here || [];
  const src = h('fieldset', {}, h('legend', {}, 'Live position'),
    ...[['none', 'None'], ['serial', 'USB or serial GPS receiver'], ['phone', 'Phone app (GPS2IP) over Wi-Fi, hotspot or Bluetooth']].map(([v, l]) =>
      h('label', { class: 'radio' }, h('input', { type: 'radio', name: 'pos-src', id: `pos-src-${v}`, value: v, checked: D.src === v ? true : null, onchange: set('src', true) }), ` ${l}`)));

  const kids = [src];
  if (D.src === 'serial') {
    const known = (st.serialPorts || []).map((p) => {
      const radio = (st.radioPaths || []).includes(p.name);
      return h('option', { value: p.name }, `${p.what || 'Serial port'}${radio ? ' (used by a radio)' : ''}`);
    });
    kids.push(h('fieldset', {}, h('legend', {}, 'GPS receiver'),
      field('pos-serial', 'Serial port', h('span', { class: 'inline' },
        input('pos-serial', 'serial', { list: 'pos-serial-list', placeholder: 'COM9', autocomplete: 'off' }),
        h('datalist', { id: 'pos-serial-list' }, ...known),
        h('button', { class: 'btn quiet', type: 'button', onclick: refreshPosEnv }, 'Refresh list')),
      known.length ? `Ports on this computer: ${(st.serialPorts || []).map((p) => p.name).join(', ')}.` : 'No serial ports found. Plug in the GPS, then click Refresh list.'),
      field('pos-baud', 'Speed', select('pos-baud', 'baud', [[4800, '4800 baud (most GPS receivers)'], [9600, '9600 baud']]),
        'If the status says "no data", try the other speed.')));
  }
  if (D.src === 'phone') {
    const steps = gps2ipSteps(D, here);
    const rows = [field('pos-method', 'GPS2IP connection method', select('pos-method', 'method', GPS2IP_METHODS, true))];
    if (D.method === 'socket') {
      rows.push(field('pos-phone', "Phone's address", h('span', { class: 'inline' }, input('pos-phone', 'phone', { placeholder: HOTSPOT_PHONE }),
        h('button', { class: 'btn quiet', type: 'button', onclick: () => { D.phone = HOTSPOT_PHONE; F.dirty = true; drawPosForm(); } }, `iPhone hotspot (${HOTSPOT_PHONE})`))));
    }
    if (D.method === 'multicast') rows.push(field('pos-group', 'Multicast group', input('pos-group', 'group', { placeholder: '239.255.1.1' })));
    rows.push(field('pos-port', 'Port', input('pos-port', 'port', { inputmode: 'numeric', style: 'max-width:110px' })));
    const inbound = D.method !== 'socket';
    kids.push(h('fieldset', {}, h('legend', {}, 'Phone app'), ...rows,
      h('div', { class: 'steps' }, ...steps.map((t) => h('p', {}, t)),
        inbound ? h('p', {}, 'Windows asks once whether aetherdv may accept connections. Allow it, also on public networks: a phone hotspot usually counts as public.') : null,
        inbound ? h('p', { class: 'muted' }, `This computer's address${here.length > 1 ? 'es' : ''} now: ${here.join(', ') || 'unknown'}. `,
          h('button', { class: 'btn quiet', type: 'button', onclick: refreshPosEnv }, 'Check again')) : null)));
  }

  kids.push(h('fieldset', {}, h('legend', {}, D.src === 'none' ? 'Fixed position' : 'Fixed position (used when the GPS has no fix)'),
    h('label', { class: 'radio' }, h('input', { type: 'checkbox', id: 'pos-fixed', checked: D.fixed ? true : null, onchange: set('fixed', true) }), ' Use a fixed position'),
    D.fixed ? field('pos-lat', 'Latitude', h('span', { class: 'inline' }, input('pos-lat', 'lat', { inputmode: 'decimal', placeholder: '33.749', style: 'max-width:140px' }),
      gpsFresh() ? h('button', { class: 'btn quiet', type: 'button', onclick: () => { D.lat = S.gps.fix.lat.toFixed(5); D.lon = S.gps.fix.lon.toFixed(5); F.dirty = true; drawPosForm(); } }, 'Use the current GPS fix') : null),
    'Decimal degrees; south is negative.') : null,
    D.fixed ? field('pos-lon', 'Longitude', input('pos-lon', 'lon', { inputmode: 'decimal', placeholder: '-84.388', style: 'max-width:140px' }), 'West is negative.') : null));

  const ports = st.ports || [];
  const symOpts = SYMBOLS.some(([v]) => v === D.symbol) ? SYMBOLS : [...SYMBOLS, [D.symbol, `Other (${D.symbol})`]];
  const sendRows = [
    field('pos-symbol', 'Symbol on maps', select('pos-symbol', 'symbol', symOpts)),
    field('pos-comment', 'Comment', input('pos-comment', 'comment', { placeholder: 'Mobile', maxlength: 40 }), 'Sent with the position, such as "Mobile" or "Fulton EOC".'),
  ];
  if (D.src !== 'none') {
    sendRows.push(field('pos-auto', 'Send automatically', select('pos-auto', 'auto', AUTO_MIN.map((m) => [m, m ? `Every ${m} min, after moving 200 m` : 'Off (only when I click Send my position)']), true)));
    if (Number(D.auto) > 0 && ports.length > 1) {
      sendRows.push(field('pos-autoport', 'On port', select('pos-autoport', 'autoPort', [['', 'Choose a port'], ...ports.map((p) => [p, p])])));
    }
  }
  kids.push(h('fieldset', {}, h('legend', {}, 'Sending'), ...sendRows));

  const file = st.file || {};
  const fileHas = [file.gps ? '[gps]' : null, file.position ? '[position]' : null].filter(Boolean);
  const where = st.chosenInApp
    ? `Saved in the app. These settings replace ${fileHas.length ? fileHas.join(' and ') : '[gps] and [position]'} in the configuration file until you change those sections in the file.`
    : fileHas.length ? `Now using ${fileHas.join(' and ')} from the configuration file. Saving here replaces them.` : '';
  kids.push(h('div', { class: 'pos-actions' },
    h('button', { class: 'btn primary', type: 'button', id: 'pos-save', disabled: F.busy ? true : null, onclick: savePosition }, F.busy ? 'Saving…' : 'Save and use now'),
    st.chosenInApp && fileHas.length ? h('button', { class: 'btn', type: 'button', onclick: resetPosition }, 'Use the configuration file instead') : null,
    F.error ? h('p', { class: 'error-text', role: 'alert' }, F.error) : null,
    where ? h('p', { class: 'muted' }, where) : null));

  F.body.replaceChildren(...kids);
  if (focusId) {
    const el = document.getElementById(focusId);
    if (el) el.focus();
  }
}

// Look again for serial ports and this computer's addresses (after
// plugging in a GPS or joining a hotspot), keeping the draft.
async function refreshPosEnv() {
  try {
    const st = await Engine.call('position.settings', {});
    Object.assign(S.posSettings, { here: st.here, serialPorts: st.serialPorts, radioPaths: st.radioPaths });
  } catch (e) {
    if (PosForm) PosForm.error = e.message;
  }
  if (PosForm) drawPosForm();
}

async function savePosition() {
  const F = PosForm;
  const out = posFromDraft(F.D, S.posSettings.ports || []);
  if (out.error) {
    F.error = out.error;
    drawPosForm();
    return;
  }
  F.busy = true;
  drawPosForm();
  try {
    const st = await Engine.call('position.configure', { gps: out.gps, position: out.position });
    S.posSettings = st;
    PosForm = null;
    S.posNote = '';
    S.posSaved = Date.now();
  } catch (e) {
    F.busy = false;
    F.error = e.message;
    drawPosForm();
    return;
  }
  render();
}

async function resetPosition() {
  if (!window.confirm('Go back to [gps] and [position] in the configuration file? The settings saved in the app are removed.')) return;
  try {
    S.posSettings = await Engine.call('position.reset', {});
    PosForm = null;
  } catch (e) {
    PosForm.error = e.message;
    drawPosForm();
    return;
  }
  render();
}

// ---------------------------------------------------------------- map
// Positions heard, on a map that works with no internet. Streets come from
// offline maps downloaded in the desktop app (OpenStreetMap data, from the
// Protomaps daily build) and are drawn here from their vector tiles. Over
// them: grid squares, range rings, stations, distance and bearing.

const EARTH_M = 40075016.686; // circumference at the equator
const MAP_MIN_K = 256; // whole world in 256 px
const MAP_MAX_K = 256 * 2 ** 19;
const MAP_MAX_TILES = 250000; // the shell refuses larger downloads too

const M = {
  root: null, svg: null, canvas: null, hint: null, list: null, wrap: null, dlBox: null, dlBtn: null,
  cx: 0.5, cy: 0.42, k: 0, // view centre (world units 0..1) and px per world unit
  fitted: false, selected: null, drag: null,
  // Miles where they are the custom, otherwise km; kept per computer.
  units: (() => {
    try {
      const u = localStorage.getItem('aether.mapUnits');
      if (u === 'mi' || u === 'km') return u;
    } catch { /* not kept */ }
    return /^en-(US|GB|LR|MM)$/.test(navigator.language || '') ? 'mi' : 'km';
  })(),
};
const KM_PER = { km: 1, mi: 1.609344 };

const mercX = (lon) => (lon + 180) / 360;
const mercY = (lat) => {
  const r = (Math.max(Math.min(lat, 85.05), -85.05) * Math.PI) / 180;
  return (1 - Math.log(Math.tan(r) + 1 / Math.cos(r)) / Math.PI) / 2;
};
const unmercX = (x) => x * 360 - 180;
const unmercY = (y) => (Math.atan(Math.sinh(Math.PI * (1 - 2 * y))) * 180) / Math.PI;

// Great-circle distance (km) and initial bearing (degrees).
function distKm(a, b) {
  const r = Math.PI / 180;
  const dLat = (b.lat - a.lat) * r;
  const dLon = (b.lon - a.lon) * r;
  const x = Math.sin(dLat / 2) ** 2 + Math.cos(a.lat * r) * Math.cos(b.lat * r) * Math.sin(dLon / 2) ** 2;
  return 12742 * Math.asin(Math.min(1, Math.sqrt(x)));
}
function bearingDeg(a, b) {
  const r = Math.PI / 180;
  const y = Math.sin((b.lon - a.lon) * r) * Math.cos(b.lat * r);
  const x = Math.cos(a.lat * r) * Math.sin(b.lat * r) - Math.sin(a.lat * r) * Math.cos(b.lat * r) * Math.cos((b.lon - a.lon) * r);
  return ((Math.atan2(y, x) / r) + 360) % 360;
}
// A distance in the map's units (the other in its tooltip).
function fmtUnits(km, units = M.units) {
  const v = km / KM_PER[units];
  return `${v < 10 ? v.toFixed(1) : Math.round(v).toLocaleString()} ${units}`;
}
const fmtMB = (n) => (n >= 1e9 ? `${(n / 1e9).toFixed(1)} GB` : n >= 1e7 ? `${Math.round(n / 1e6)} MB` : `${(n / 1e6).toFixed(1)} MB`);

// ---- offline map tiles

// A Mapbox Vector Tile (protocol buffers): layers of features, geometry in
// tile units (0..extent) as rings of x, y pairs.
function mvtDecode(b) {
  const dv = new DataView(b.buffer, b.byteOffset, b.byteLength);
  const td = new TextDecoder();
  let p = 0;
  const varint = () => {
    let v = 0;
    let s = 1;
    let c;
    do {
      c = b[p++];
      v += (c & 0x7f) * s;
      s *= 128;
    } while (c & 0x80 && p < b.length);
    return v;
  };
  const skip = (t) => {
    if (t === 0) varint();
    else if (t === 1) p += 8;
    else if (t === 2) p += varint();
    else if (t === 5) p += 4;
    else throw new Error('not a vector tile');
  };
  const text = () => {
    const n = varint();
    p += n;
    return td.decode(b.subarray(p - n, p));
  };
  const zz = (v) => (v % 2 ? -(v + 1) / 2 : v / 2);
  const geometry = (end) => {
    const rings = [];
    let ring = null;
    let x = 0;
    let y = 0;
    while (p < end) {
      const ci = varint();
      const cmd = ci & 7;
      const n = Math.floor(ci / 8);
      if (cmd === 1 || cmd === 2) {
        for (let i = 0; i < n; i++) {
          x += zz(varint());
          y += zz(varint());
          if (cmd === 1 || !ring) {
            ring = [x, y];
            rings.push(ring);
          } else ring.push(x, y);
        }
      }
    }
    return rings;
  };
  const layers = [];
  while (p < b.length) {
    const tag = varint();
    if (tag >> 3 !== 3 || (tag & 7) !== 2) {
      skip(tag & 7);
      continue;
    }
    const end = varint() + p;
    const L = { name: '', extent: 4096, keys: [], values: [], spans: [] };
    while (p < end) {
      const t = varint();
      const f = t >> 3;
      if (f === 1) L.name = text();
      else if (f === 2) {
        const n = varint();
        L.spans.push([p, p + n]);
        p += n;
      } else if (f === 3) L.keys.push(text());
      else if (f === 4) {
        const vend = varint() + p;
        let v = null;
        while (p < vend) {
          const vt = varint();
          const vf = vt >> 3;
          if (vf === 1) v = text();
          else if (vf === 2) { v = dv.getFloat32(p, true); p += 4; }
          else if (vf === 3) { v = dv.getFloat64(p, true); p += 8; }
          else if (vf === 4 || vf === 5) v = varint();
          else if (vf === 6) v = zz(varint());
          else if (vf === 7) v = varint() !== 0;
          else skip(vt & 7);
        }
        L.values.push(v);
      } else if (f === 5) L.extent = varint();
      else skip(t & 7);
    }
    L.features = L.spans.map(([s, e]) => {
      p = s;
      const ft = { type: 0, props: {}, rings: [] };
      while (p < e) {
        const t = varint();
        const f = t >> 3;
        if (f === 2) {
          const tend = varint() + p;
          while (p < tend) {
            const k = varint();
            ft.props[L.keys[k]] = L.values[varint()];
          }
        } else if (f === 3) ft.type = varint();
        else if (f === 4) ft.rings = geometry(varint() + p);
        else skip(t & 7);
      }
      return ft;
    });
    p = end;
    layers.push(L);
  }
  return layers;
}

// Colours: a dark map, quiet enough for the stations to stand out.
const MAP_COL = {
  nomap: '#161512', water: '#1c2830', land: '#22211d',
  'lc-urban': '#262521', 'lc-farm': '#24251e', 'lc-grass': '#242a1f', 'lc-forest': '#212b1f', 'lc-sand': '#2b2822', 'lc-ice': '#33363a',
  'lu-built': '#292722', 'lu-civic': '#2d2826', 'lu-paved': '#2c2a25', 'lu-green': '#243021',
  building: '#312f29',
};
const FILL_ORDER = ['land', 'lc-urban', 'lc-farm', 'lc-grass', 'lc-forest', 'lc-sand', 'lc-ice',
  'lu-built', 'lu-civic', 'lu-paved', 'lu-green', 'water', 'building'];
// Lines: colour, width in px at zoom stops (geometric between), shown
// from zoom `min`; `casing` draws a dark edge first.
const MAP_LINES = {
  stream: { color: '#2b3e4b', w: [[12, 0.5], [18, 2]], min: 12 },
  river: { color: '#2b3e4b', w: [[8, 0.8], [14, 2], [18, 6]], min: 8 },
  'bd-country': { color: '#7a7064', w: [[2, 0.8], [10, 1.6]], dash: [6, 3], min: 0 },
  'bd-region': { color: '#5a534a', w: [[4, 0.6], [10, 1.2]], dash: [4, 3], min: 4 },
  'rd-rail': { color: '#55514a', w: [[10, 0.6], [18, 2]], dash: [5, 3], min: 10 },
  'rd-path': { color: '#47443d', w: [[14.5, 0.6], [18, 1.5]], dash: [3, 2], min: 14.5 },
  'rd-service': { color: '#3b3833', w: [[14, 0.6], [18, 4]], min: 14 },
  'rd-minor': { color: '#45423b', w: [[12, 0.5], [14, 1.2], [16, 3.5], [18, 8]], min: 12 },
  'rd-major': { color: '#5d584e', casing: '#1a1916', w: [[7, 0.5], [12, 1.3], [14, 2.4], [18, 11]], min: 7 },
  'rd-highway': { color: '#7b715f', casing: '#1a1916', w: [[5, 0.7], [10, 1.6], [14, 3.2], [18, 13]], min: 0 },
};
const LINE_ORDER = ['stream', 'river', 'bd-region', 'bd-country', 'rd-rail', 'rd-path', 'rd-service', 'rd-minor', 'rd-major', 'rd-highway'];
const GREEN = new Set(['park', 'grass', 'garden', 'golf_course', 'nature_reserve', 'forest', 'wood', 'cemetery', 'recreation_ground',
  'playground', 'dog_park', 'pitch', 'village_green', 'allotments', 'meadow', 'national_park', 'protected_area', 'scrub', 'grassland', 'orchard', 'farmland']);
const BUILT = new Set(['commercial', 'industrial', 'retail', 'railway', 'military', 'brownfield', 'landfill', 'construction', 'quarry']);
const CIVIC = new Set(['hospital', 'school', 'university', 'college', 'kindergarten', 'zoo', 'aerodrome', 'theme_park']);
const PAVED = new Set(['pedestrian', 'platform', 'runway', 'taxiway', 'apron', 'parking']);
const LANDCOVER = { urban_area: 'lc-urban', farmland: 'lc-farm', grassland: 'lc-grass', scrub: 'lc-grass', forest: 'lc-forest', barren: 'lc-sand', glacier: 'lc-ice' };

function mapStyleOf(layer, f) {
  const kind = f.props.kind;
  switch (layer) {
    case 'earth': return f.type === 3 ? 'land' : null;
    case 'landcover': return LANDCOVER[kind] || null;
    case 'landuse':
      if (GREEN.has(kind)) return 'lu-green';
      if (BUILT.has(kind)) return 'lu-built';
      if (CIVIC.has(kind)) return 'lu-civic';
      if (PAVED.has(kind)) return 'lu-paved';
      if (kind === 'beach' || kind === 'sand') return 'lc-sand';
      return null;
    case 'water':
      if (f.type === 3) return 'water';
      return f.type === 2 ? (kind === 'river' ? 'river' : 'stream') : null;
    case 'buildings': return f.type === 3 ? 'building' : null;
    case 'boundaries': return kind === 'country' ? 'bd-country' : kind === 'region' ? 'bd-region' : null;
    case 'roads':
      if (f.type !== 2) return null;
      if (kind === 'highway') return 'rd-highway';
      if (kind === 'major_road') return 'rd-major';
      if (kind === 'minor_road') return 'rd-minor';
      if (kind === 'path') return 'rd-path';
      if (kind === 'rail') return 'rd-rail';
      if (kind === 'other') return 'rd-service';
      return null;
    default: return null;
  }
}

// A decoded tile, ready to draw: one Path2D per style, and place names.
function mapTile(bytes) {
  const t = { extent: 4096, paths: new Map(), labels: [] };
  for (const L of mvtDecode(bytes)) {
    t.extent = L.extent;
    if (L.name === 'places') {
      for (const f of L.features) {
        const name = f.props['name:en'] || f.props.name;
        if (f.type !== 1 || !name || !f.rings.length) continue;
        const [x, y] = f.rings[0];
        if (x < 0 || y < 0 || x >= L.extent || y >= L.extent) continue; // in a neighbour's buffer
        t.labels.push({ name, kind: f.props.kind, min: Number(f.props.min_zoom) || 0, x, y });
      }
      continue;
    }
    for (const f of L.features) {
      const st = mapStyleOf(L.name, f);
      if (!st) continue;
      let path = t.paths.get(st);
      if (!path) t.paths.set(st, (path = new Path2D()));
      for (const r of f.rings) {
        path.moveTo(r[0], r[1]);
        for (let i = 2; i < r.length; i += 2) path.lineTo(r[i], r[i + 1]);
        if (f.type === 3) path.closePath();
      }
    }
  }
  t.labels.sort((a, b) => a.min - b.min);
  return t;
}

// Tiles asked for (z/x/y: state, and the tile drawn for it) and the tiles
// the shell sent (a lower zoom when no map has that one).
const Base = { req: new Map(), src: new Map(), queue: [], inflight: 0, maps: null, folder: '', raf: 0, topLabel: '' };
const tauriCore = () => window.__TAURI__ && window.__TAURI__.core;

function baseReset() {
  Base.req.clear();
  Base.src.clear();
  Base.queue = [];
}

function baseRedraw() {
  if (!Base.raf) Base.raf = requestAnimationFrame(() => { Base.raf = 0; drawMap(); });
}

function basePump() {
  const t = tauriCore();
  if (!t) return;
  while (Base.inflight < 6 && Base.queue.length) {
    const key = Base.queue.pop(); // the newest view first
    const r = Base.req.get(key);
    if (!r || r.state !== 'queued') continue;
    r.state = 'loading';
    const [z, x, y] = key.split('/').map(Number);
    Base.inflight++;
    t.invoke('map_tile', { z, x, y })
      .then((buf) => {
        const b = new Uint8Array(buf);
        if (!b.length) {
          Base.req.set(key, { state: 'none' });
          return;
        }
        const dz = b[0];
        const src = `${z - dz}/${x >> dz}/${y >> dz}`;
        if (!Base.src.has(src)) Base.src.set(src, mapTile(b.subarray(1)));
        Base.req.set(key, { state: 'ready', src });
      })
      .catch(() => Base.req.set(key, { state: 'none' }))
      .finally(() => {
        Base.inflight--;
        // Keep memory bounded: forget the oldest tiles.
        if (Base.src.size > 400) {
          const drop = [...Base.src.keys()].slice(0, 100);
          for (const k of drop) Base.src.delete(k);
          for (const [k, r] of Base.req) if (r.state === 'ready' && !Base.src.has(r.src)) Base.req.delete(k);
        }
        basePump();
        baseRedraw();
      });
  }
}

// The tile drawn for z/x/y now: its own, or a loaded one of lower zoom.
function baseTileFor(z, x, y) {
  for (let d = 0; d <= z; d++) {
    const r = Base.req.get(`${z - d}/${x >> d}/${y >> d}`);
    if (r && r.state === 'ready' && Base.src.has(r.src)) return r.src;
    if (r && r.state === 'none') return null;
  }
  return null;
}

function lineWidth(spec, zd) {
  const st = spec.w;
  if (zd <= st[0][0]) return st[0][1];
  for (let i = 1; i < st.length; i++) {
    const [z0, w0] = st[i - 1];
    const [z1, w1] = st[i];
    if (zd <= z1) return w0 * (w1 / w0) ** ((zd - z0) / (z1 - z0));
  }
  return st[st.length - 1][1];
}

function drawBase(w, hgt) {
  const c = M.canvas;
  if (!c) return;
  const dpr = window.devicePixelRatio || 1;
  if (c.width !== Math.round(w * dpr) || c.height !== Math.round(hgt * dpr)) {
    c.width = Math.round(w * dpr);
    c.height = Math.round(hgt * dpr);
    c.style.width = `${w}px`;
    c.style.height = `${hgt}px`;
  }
  const ctx = c.getContext('2d');
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.fillStyle = MAP_COL.nomap;
  ctx.fillRect(0, 0, w, hgt);
  Base.topLabel = '';
  if (!tauriCore() || !Base.maps || !Base.maps.length) return;

  const zd = Math.log2(M.k / 256);
  const z = Math.max(0, Math.min(15, Math.round(zd)));
  const n = 2 ** z;
  const tx0 = Math.floor((M.cx - w / 2 / M.k) * n);
  const tx1 = Math.floor((M.cx + w / 2 / M.k) * n);
  const ty0 = Math.max(0, Math.floor((M.cy - hgt / 2 / M.k) * n));
  const ty1 = Math.min(n - 1, Math.floor((M.cy + hgt / 2 / M.k) * n));
  const visible = new Set();
  const items = new Map();
  for (let tx = tx0; tx <= tx1; tx++) {
    for (let ty = ty0; ty <= ty1; ty++) {
      const wx = ((tx % n) + n) % n;
      const key = `${z}/${wx}/${ty}`;
      visible.add(key);
      if (!Base.req.has(key)) {
        Base.req.set(key, { state: 'queued' });
        Base.queue.push(key);
      }
      const src = baseTileFor(z, wx, ty);
      if (!src) continue;
      const sz = Number(src.split('/')[0]);
      const d = z - sz;
      const sxu = Math.floor(tx / 2 ** d); // unwrapped, for its place on screen
      const sy = ty >> d;
      items.set(`${sz}/${sxu}/${sy}`, { sz, sxu, sy, t: Base.src.get(src) });
    }
  }
  // Tiles no longer on screen are not fetched.
  Base.queue = Base.queue.filter((k) => {
    if (visible.has(k)) return true;
    Base.req.delete(k);
    return false;
  });
  basePump();

  const sx = (x) => (x - M.cx) * M.k + w / 2;
  const sy = (y) => (y - M.cy) * M.k + hgt / 2;
  const list = [...items.values()].sort((a, b) => a.sz - b.sz);
  const labels = [];
  for (const it of list) {
    const size = M.k / 2 ** it.sz;
    const ox = sx(it.sxu / 2 ** it.sz);
    const oy = sy(it.sy / 2 ** it.sz);
    const t = it.t;
    const s = size / t.extent;
    ctx.save();
    ctx.beginPath();
    ctx.rect(ox, oy, size, size);
    ctx.clip();
    ctx.fillStyle = MAP_COL.water;
    ctx.fillRect(ox, oy, size, size);
    ctx.setTransform(dpr * s, 0, 0, dpr * s, dpr * ox, dpr * oy);
    for (const k of FILL_ORDER) {
      const p = t.paths.get(k);
      if (!p || (k === 'building' && zd < 14)) continue;
      ctx.fillStyle = MAP_COL[k];
      ctx.fill(p);
    }
    ctx.lineJoin = 'round';
    ctx.lineCap = 'round';
    for (const casing of [true, false]) {
      for (const k of LINE_ORDER) {
        const spec = MAP_LINES[k];
        const p = t.paths.get(k);
        if (!p || zd < spec.min || (casing && (!spec.casing || zd < 11))) continue;
        const px = lineWidth(spec, zd) + (casing ? 1.5 : 0);
        ctx.strokeStyle = casing ? spec.casing : spec.color;
        ctx.lineWidth = px / s;
        ctx.setLineDash(spec.dash && !casing ? spec.dash.map((v) => v / s) : []);
        ctx.stroke(p);
      }
    }
    ctx.restore();
    for (const l of t.labels) {
      if (zd + 0.5 < l.min) continue;
      labels.push({ ...l, x: ox + l.x * s, y: oy + l.y * s });
    }
  }

  // Place names, larger places first, none overlapping.
  labels.sort((a, b) => a.min - b.min);
  const taken = [];
  const seen = new Set();
  ctx.textAlign = 'center';
  ctx.textBaseline = 'middle';
  ctx.lineJoin = 'round';
  for (const l of labels) {
    if (seen.has(l.name)) continue;
    const big = l.kind === 'country' || (l.kind === 'locality' && l.min <= 7);
    const minor = l.kind === 'neighbourhood' || l.kind === 'macrohood' || l.kind === 'region';
    ctx.font = `${minor ? 'italic 400 11px' : big ? '600 13px' : '500 12px'} "IBM Plex Sans", sans-serif`;
    const tw = ctx.measureText(l.name).width;
    const box = [l.x - tw / 2 - 4, l.y - 9, l.x + tw / 2 + 4, l.y + 9];
    if (box[0] < 0 || box[1] < 0 || box[2] > w || box[3] > hgt) continue;
    if (taken.some((b) => box[0] < b[2] && box[2] > b[0] && box[1] < b[3] && box[3] > b[1])) continue;
    taken.push(box);
    seen.add(l.name);
    if (!Base.topLabel && !minor) Base.topLabel = l.name;
    ctx.strokeStyle = MAP_COL.nomap;
    ctx.lineWidth = 3;
    ctx.strokeText(l.name, l.x, l.y);
    ctx.fillStyle = minor ? '#99938a' : big ? '#e7e2d7' : '#c9c3b6';
    ctx.fillText(l.name, l.x, l.y);
  }
}

// ---- offline maps: list, download, delete

const MAP_DETAIL = [
  [10, 'Highways and towns', 'Highways and towns'],
  [12, 'Main roads', 'Main roads'],
  [14, 'Every street and building', 'Every street'],
  [15, 'Most detail (about twice the size)', 'Most detail'],
];
const detailName = (z) => (MAP_DETAIL.find(([v]) => v === z) || [z, '', `Zoom ${z}`])[2];
const Dl = { open: false, name: '', zoom: 14, plan: null, planView: '', checking: false, busy: false, progress: null, error: '', note: '', listening: false };

async function loadMaps() {
  const t = tauriCore();
  if (!t) return;
  try {
    const r = await t.invoke('maps_list');
    Base.maps = r.maps;
    Base.folder = r.folder;
  } catch (e) {
    Base.maps = [];
    Dl.error = String(e);
  }
  if (!Dl.listening && window.__TAURI__.event) {
    Dl.listening = true;
    window.__TAURI__.event.listen('maps-progress', (e) => {
      Dl.progress = e.payload;
      dlProgressShow();
    });
  }
  drawMapDl();
  drawMap();
}

// The area on screen, in degrees.
function screenArea() {
  const { w, h: hgt } = mapSize();
  const lon = (v) => Math.max(-180, Math.min(180, v));
  return {
    west: lon(unmercX(M.cx - w / 2 / M.k)),
    east: lon(unmercX(M.cx + w / 2 / M.k)),
    north: unmercY(Math.max(0, M.cy - hgt / 2 / M.k)),
    south: unmercY(Math.min(1, M.cy + hgt / 2 / M.k)),
  };
}

function areaTiles(a, zmax) {
  let total = 0;
  for (let z = 0; z <= zmax; z++) {
    const n = 2 ** z;
    const c = (v) => Math.min(n - 1, Math.max(0, Math.floor(v * n)));
    total += (c(mercX(a.east)) - c(mercX(a.west)) + 1) * (c(mercY(a.south)) - c(mercY(a.north)) + 1);
  }
  return total;
}

const viewSig = () => {
  const { w, h: hgt } = mapSize();
  return `${M.cx.toFixed(7)},${M.cy.toFixed(7)},${M.k.toFixed(1)},${w},${hgt}`;
};

const inMap = (m, lat, lon) => lon >= m.bounds[0] && lon <= m.bounds[2] && lat >= m.bounds[1] && lat <= m.bounds[3];

async function dlCheck() {
  const t = tauriCore();
  Dl.error = '';
  Dl.note = '';
  Dl.plan = null;
  const area = { ...screenArea(), maxZoom: Dl.zoom };
  const n = areaTiles(area, Dl.zoom);
  if (n > MAP_MAX_TILES) {
    Dl.error = `The area on screen needs ${n.toLocaleString()} map tiles at this detail; the most is ${MAP_MAX_TILES.toLocaleString()}. Zoom in, or choose less detail.`;
    drawMapDl();
    return;
  }
  Dl.checking = true;
  drawMapDl();
  try {
    Dl.plan = { ...(await t.invoke('maps_plan', { area })), area };
    Dl.planView = viewSig();
  } catch (e) {
    Dl.error = String(e);
  }
  Dl.checking = false;
  drawMapDl();
}

async function dlStart() {
  const t = tauriCore();
  const plan = Dl.plan;
  if (!t || !plan) return;
  const name = Dl.name.trim() || Base.topLabel || gridSquare(unmercY(M.cy), unmercX(M.cx)).slice(0, 4);
  Dl.busy = true;
  Dl.error = '';
  Dl.note = '';
  Dl.progress = { done: 0, total: plan.bytes };
  drawMapDl();
  try {
    const m = await t.invoke('maps_download', { name, area: plan.area });
    Dl.note = `Downloaded ${m.name} (${fmtMB(m.bytes)}). It works with no internet.`;
    Dl.plan = null;
    Dl.name = '';
  } catch (e) {
    Dl.error = String(e) === 'cancelled' ? 'Download cancelled.' : String(e);
  }
  Dl.busy = false;
  Dl.progress = null;
  baseReset();
  await loadMaps();
}

async function dlDelete(m) {
  if (!confirm(`Delete the offline map ${m.name} (${fmtMB(m.bytes)})?`)) return;
  try {
    await tauriCore().invoke('maps_delete', { file: m.file });
    Dl.note = `Deleted ${m.name}.`;
  } catch (e) {
    Dl.error = String(e);
  }
  baseReset();
  await loadMaps();
}

function dlShow(m) {
  const { w, h: hgt } = mapSize();
  const [west, south, east, north] = m.bounds;
  M.cx = (mercX(west) + mercX(east)) / 2;
  M.cy = (mercY(north) + mercY(south)) / 2;
  const span = Math.max(mercX(east) - mercX(west), (mercY(south) - mercY(north)) * (w / hgt));
  M.k = Math.min(Math.max((w - 40) / span, MAP_MIN_K), MAP_MAX_K);
  M.fitted = true;
  drawMap();
}

function dlProgressShow() {
  const bar = M.dlBox && M.dlBox.querySelector('progress');
  const txt = M.dlBox && M.dlBox.querySelector('.dl-count');
  if (!bar || !Dl.progress) return;
  bar.max = Dl.progress.total || 1;
  bar.value = Dl.progress.done;
  txt.textContent = `${fmtMB(Dl.progress.done)} of ${fmtMB(Dl.progress.total)}`;
}

function drawMapDl() {
  if (!M.dlBox) return;
  M.dlBox.hidden = !Dl.open;
  if (M.dlBtn) M.dlBtn.setAttribute('aria-pressed', String(Dl.open));
  if (!Dl.open) return;
  const t = tauriCore();
  const attr = h('p', { class: 'muted dl-attr' }, 'Map data © ',
    h('a', { href: 'https://www.openstreetmap.org/copyright', onclick: (e) => { e.preventDefault(); openLink('https://www.openstreetmap.org/copyright'); } }, 'OpenStreetMap contributors'),
    ', from the ', h('a', { href: 'https://protomaps.com', onclick: (e) => { e.preventDefault(); openLink('https://protomaps.com'); } }, 'Protomaps'), ' daily build.');
  const head = h('div', { class: 'dl-head' }, h('h2', {}, 'Offline maps'),
    h('button', { class: 'btn quiet', type: 'button', title: 'Close offline maps', 'aria-label': 'Close offline maps', onclick: () => { Dl.open = false; drawMapDl(); drawMap(); } }, '✕'));
  if (!t) {
    M.dlBox.replaceChildren(head, h('p', {}, 'Offline maps are downloaded and shown by the desktop app. This browser window shows grid squares and stations only.'), attr);
    return;
  }
  const maps = Base.maps || [];
  const list = maps.length
    ? h('ul', { class: 'dl-maps' }, ...maps.map((m) => h('li', {},
      h('div', { class: 'dl-name' }, m.name),
      h('div', { class: 'muted' }, `${detailName(m.maxZoom)}, ${fmtMB(m.bytes)}${m.created ? `, ${new Date(m.created * 1000).toLocaleDateString()}` : ''}`),
      h('div', { class: 'dl-acts' },
        h('button', { class: 'btn', type: 'button', onclick: () => dlShow(m) }, 'Show'),
        h('button', { class: 'btn', type: 'button', disabled: Dl.busy ? true : null, onclick: () => dlDelete(m) }, 'Delete')))))
    : h('p', { class: 'muted' }, 'No offline maps yet. Move the map to the area you want, then download it below.');

  const plan = Dl.plan;
  const form = h('div', { class: 'dl-form' },
    h('h3', {}, 'Download the area on screen'),
    h('label', { class: 'dl-row' }, h('span', {}, 'Name'),
      h('input', { class: 'field', type: 'text', maxlength: 60, value: Dl.name, placeholder: Base.topLabel || 'Name of this area', disabled: Dl.busy ? true : null,
        oninput: (e) => { Dl.name = e.target.value; } })),
    h('label', { class: 'dl-row' }, h('span', {}, 'Detail'),
      h('select', { class: 'field', disabled: Dl.busy ? true : null, onchange: (e) => { Dl.zoom = Number(e.target.value); Dl.plan = null; drawMapDl(); } },
        ...MAP_DETAIL.map(([z, l]) => h('option', { value: z, selected: Dl.zoom === z ? true : null }, l)))),
    Dl.busy
      ? h('div', { class: 'dl-progress' }, h('progress', { max: 1, value: 0 }), h('span', { class: 'dl-count muted' }, 'Starting…'),
        h('button', { class: 'btn', type: 'button', onclick: () => tauriCore().invoke('maps_cancel') }, 'Cancel'))
      : plan
        ? h('div', { class: 'dl-plan' },
          plan.tooLarge
            ? h('p', { class: 'error-text' }, `This area is ${fmtMB(plan.bytes)} at this detail, more than the 4 GB limit. Zoom in, or choose less detail.`)
            : h('p', {}, `About ${fmtMB(plan.bytes)}. The download needs internet; the map then works without it.`),
          h('div', { class: 'dl-acts' },
            plan.tooLarge ? null : h('button', { class: 'btn primary', type: 'button', onclick: dlStart }, 'Download'),
            h('button', { class: 'btn', type: 'button', onclick: () => { Dl.plan = null; drawMapDl(); } }, 'Change')))
        : h('div', { class: 'dl-acts' },
          h('button', { class: 'btn', type: 'button', disabled: Dl.checking ? true : null, onclick: dlCheck }, Dl.checking ? 'Checking the size…' : 'Check size')),
    Dl.error ? h('p', { class: 'error-text', role: 'alert' }, Dl.error) : null,
    Dl.note ? h('p', { class: 'ok-text', role: 'status' }, Dl.note) : null);
  M.dlBox.replaceChildren(head, list, form, attr);
  dlProgressShow();
}

// What the map says when it has no streets to show.
function drawMapHint() {
  if (!M.hint) return;
  const t = tauriCore();
  const zd = Math.log2(M.k / 256);
  const open = () => { Dl.open = true; drawMapDl(); drawMap(); };
  let msg = null;
  if (!t) msg = ['Street maps show in the desktop app.'];
  else if (Base.maps && !Base.maps.length) msg = ['No offline map yet.', Dl.open ? null : h('button', { class: 'btn', type: 'button', onclick: open }, 'Download a map')];
  else if (Base.maps && zd >= 8 && !Base.maps.some((m) => inMap(m, unmercY(M.cy), unmercX(M.cx)))) {
    msg = ['No detailed offline map here.', Dl.open ? null : h('button', { class: 'btn', type: 'button', onclick: open }, 'Download this area')];
  }
  M.hint.hidden = !msg;
  if (msg) M.hint.replaceChildren(...msg.filter(Boolean).map((m) => (typeof m === 'string' ? h('span', {}, m) : m)));
}

// ---- stations, grid and rings

// This station's position now, and every other station's latest.
function mapPoints() {
  const live = gpsFresh();
  const own = live ? S.gps.fix : (S.ownPosition || (S.gps && S.gps.fix) || null);
  const others = [...S.positions.values()].filter((p) => p.callsign !== S.me && Number.isFinite(p.lat) && Number.isFinite(p.lon));
  return { own: own ? { lat: own.lat, lon: own.lon, live } : null, others };
}

function mapFit(w, hgt) {
  const { own, others } = mapPoints();
  const pts = [...(own ? [own] : []), ...others];
  if (!pts.length) {
    M.cx = 0.5; M.cy = 0.42; M.k = Math.max(MAP_MIN_K, w);
    return;
  }
  const xs = pts.map((p) => mercX(p.lon));
  const ys = pts.map((p) => mercY(p.lat));
  const [x0, x1, y0, y1] = [Math.min(...xs), Math.max(...xs), Math.min(...ys), Math.max(...ys)];
  M.cx = (x0 + x1) / 2;
  M.cy = (y0 + y1) / 2;
  // At least about 20 km across, so one station isn't shown at street level.
  const minSpan = 20000 / (EARTH_M * Math.cos((unmercY(M.cy) * Math.PI) / 180));
  const span = Math.max(x1 - x0, (y1 - y0) * (w / hgt), minSpan);
  M.k = Math.min(Math.max((w - 120) / span, MAP_MIN_K), MAP_MAX_K);
  M.fitted = true;
}

function mapZoom(f, px, py) {
  const { w, h: hgt } = mapSize();
  const ox = px == null ? w / 2 : px;
  const oy = py == null ? hgt / 2 : py;
  const wx = M.cx + (ox - w / 2) / M.k;
  const wy = M.cy + (oy - hgt / 2) / M.k;
  const k = Math.min(Math.max(M.k * f, MAP_MIN_K), MAP_MAX_K);
  M.cx = wx - (ox - w / 2) / k;
  M.cy = wy - (oy - hgt / 2) / k;
  M.k = k;
  drawMap();
}

function mapSize() {
  const r = M.wrap ? M.wrap.getBoundingClientRect() : { width: 600, height: 400 };
  return { w: Math.max(200, r.width), h: Math.max(160, r.height) };
}

const svgEl = (tag, attrs = {}, ...kids) => {
  const e = document.createElementNS('http://www.w3.org/2000/svg', tag);
  for (const [k, v] of Object.entries(attrs)) if (v != null) e.setAttribute(k, v);
  for (const c of kids) if (c != null) e.append(typeof c === 'string' ? document.createTextNode(c) : c);
  return e;
};

function drawMap() {
  if (!M.svg) return;
  const { w, h: hgt } = mapSize();
  if (!M.fitted) mapFit(w, hgt);
  const sx = (x) => (x - M.cx) * M.k + w / 2;
  const sy = (y) => (y - M.cy) * M.k + hgt / 2;
  const px = (p) => [sx(mercX(p.lon)), sy(mercY(p.lat))];
  M.svg.setAttribute('viewBox', `0 0 ${w} ${hgt}`);
  M.svg.setAttribute('width', w);
  M.svg.setAttribute('height', hgt);
  const g = [];

  drawBase(w, hgt);
  drawMapHint();
  // A size checked for another view no longer applies.
  if (Dl.plan && !Dl.busy && Dl.planView !== viewSig()) {
    Dl.plan = null;
    drawMapDl();
  }

  // Maidenhead grid: fields (20° x 10°), squares (2° x 1°) or subsquares
  // (5' x 2.5'), the finest whose lines are at least 70 px apart.
  const lonPx = M.k / 360;
  const levels = [[20, 10, 2], [2, 1, 4], [1 / 12, 1 / 24, 6]];
  let lv = levels[0];
  for (const l of levels) if (l[0] * lonPx >= 70) lv = l;
  const [dLon, dLat, chars] = lv;
  const lonL = unmercX(M.cx - w / 2 / M.k);
  const lonR = unmercX(M.cx + w / 2 / M.k);
  const latT = unmercY(Math.max(0, M.cy - hgt / 2 / M.k));
  const latB = unmercY(Math.min(1, M.cy + hgt / 2 / M.k));
  const grid = svgEl('g', { class: 'map-grid' });
  const lonStart = Math.floor((lonL + 180) / dLon) * dLon - 180;
  const latStart = Math.floor((latB + 90) / dLat) * dLat - 90;
  for (let lon = lonStart; lon <= lonR + 1e-9; lon += dLon) {
    const x = sx(mercX(lon));
    grid.append(svgEl('line', { x1: x, y1: 0, x2: x, y2: hgt }));
  }
  for (let lat = latStart; lat <= latT + 1e-9; lat += dLat) {
    if (lat < -85 || lat > 85) continue;
    const y = sy(mercY(lat));
    grid.append(svgEl('line', { x1: 0, y1: y, x2: w, y2: y }));
  }
  const cellW = dLon * lonPx;
  if (cellW >= 70) {
    for (let lon = lonStart; lon <= lonR; lon += dLon) {
      for (let lat = latStart; lat <= latT; lat += dLat) {
        if (lat < -85 || lat + dLat > 85) continue;
        // In the visible part of the cell, so every cell on screen is named.
        const [l, r] = [sx(mercX(lon)), sx(mercX(lon + dLon))];
        const [t, b] = [sy(mercY(lat + dLat)), sy(mercY(lat))];
        const x = Math.max(l, 0) + 4;
        const y = Math.max(t, 0) + 14;
        if (x > r - 34 || y > b - 4 || x > w || y > hgt) continue;
        grid.append(svgEl('text', { x, y }, gridSquare(lat + dLat / 2, lon + dLon / 2).slice(0, chars)));
      }
    }
  }
  g.push(grid);

  // Downloaded areas, while the offline maps panel is open.
  if (Dl.open && Base.maps) {
    const areas = svgEl('g', { class: 'map-areas' });
    for (const m of Base.maps) {
      const [west, south, east, north] = m.bounds;
      const [x0, y0, x1, y1] = [sx(mercX(west)), sy(mercY(north)), sx(mercX(east)), sy(mercY(south))];
      if (x1 < 0 || x0 > w || y1 < 0 || y0 > hgt) continue;
      areas.append(svgEl('rect', { x: x0, y: y0, width: x1 - x0, height: y1 - y0 }),
        svgEl('text', { x: Math.max(x0, 0) + 6, y: Math.max(y0, 0) + 16 }, m.name));
    }
    g.push(areas);
  }

  const { own, others } = mapPoints();
  // Range rings around this station.
  if (own) {
    const [ox, oy] = px(own);
    const pxPerKm = (1000 / (EARTH_M * Math.cos((own.lat * Math.PI) / 180))) * M.k;
    const maxR = Math.hypot(w, hgt) / 2;
    const rings = svgEl('g', { class: 'map-rings' });
    for (const v of [0.5, 1, 2, 5, 10, 20, 50, 100, 200, 500, 1000, 2000, 5000]) {
      const r = v * KM_PER[M.units] * pxPerKm;
      if (r < 45 || r > maxR) continue;
      rings.append(svgEl('circle', { cx: ox, cy: oy, r }),
        svgEl('text', { x: ox + r * 0.707 + 3, y: oy - r * 0.707 - 3 }, `${v} ${M.units}`));
    }
    g.push(rings);
  }

  // Stations: older than an hour are faded.
  const marks = svgEl('g', { class: 'map-marks' });
  const now = Date.now();
  for (const p of others) {
    const [x, y] = px(p);
    if (x < -60 || x > w + 60 || y < -30 || y > hgt + 30) continue;
    const old = now - p.receivedAt > 3600e3;
    const sel = M.selected === p.callsign;
    const tip = [`${p.callsign}, heard ${ago(p.receivedAt)} ago`, fmtPosFine(p.lat, p.lon), gridSquare(p.lat, p.lon),
      own ? `${fmtUnits(distKm(own, p))}, ${Math.round(bearingDeg(own, p))}° from here` : '', p.comment || ''].filter(Boolean).join('\n');
    marks.append(svgEl('g', { class: `map-st${old ? ' old' : ''}${sel ? ' sel' : ''}`, 'data-call': p.callsign },
      svgEl('title', {}, tip),
      svgEl('circle', { cx: x, cy: y, r: sel ? 7 : 5 }),
      svgEl('text', { x: x + 9, y: y + 4 }, p.callsign)));
  }
  if (own) {
    const [x, y] = px(own);
    marks.append(svgEl('g', { class: `map-own${own.live ? ' live' : ''}` },
      svgEl('title', {}, `${S.me} (this station)\n${fmtPosFine(own.lat, own.lon)}\n${gridSquare(own.lat, own.lon)}${own.live ? '\nLive GPS' : ''}`),
      svgEl('rect', { x: x - 6, y: y - 6, width: 12, height: 12, transform: `rotate(45 ${x} ${y})` }),
      svgEl('text', { x: x + 10, y: y + 4 }, S.me)));
  }
  g.push(marks);

  // Scale bar, bottom left.
  const midLat = unmercY(M.cy);
  const mPerPx = (EARTH_M * Math.cos((midLat * Math.PI) / 180)) / M.k;
  const nice = [0.01, 0.02, 0.05, 0.1, 0.2, 0.5, 1, 2, 5, 10, 20, 50, 100, 200, 500, 1000, 2000];
  const unitM = KM_PER[M.units] * 1000;
  const len = nice.find((v) => (v * unitM) / mPerPx >= 80) || nice[nice.length - 1];
  const bar = (len * unitM) / mPerPx;
  g.push(svgEl('g', { class: 'map-scale' },
    svgEl('line', { x1: 12, y1: hgt - 14, x2: 12 + bar, y2: hgt - 14 }),
    svgEl('text', { x: 12, y: hgt - 20 }, `${len} ${M.units}`)));

  M.svg.replaceChildren(...g);
  drawMapList(own, others);
}

function drawMapList(own, others) {
  if (!M.list) return;
  const rows = others.map((p) => ({ p, d: own ? distKm(own, p) : null }))
    .sort((a, b) => (a.d != null && b.d != null ? a.d - b.d : b.p.receivedAt - a.p.receivedAt));
  const pick = (p) => {
    M.selected = p.callsign;
    M.cx = mercX(p.lon);
    M.cy = mercY(p.lat);
    drawMap();
  };
  M.list.replaceChildren(rows.length
    ? h('table', { class: 'grid' },
      h('thead', {}, h('tr', {}, ...['Callsign', own ? 'Distance' : null, own ? 'Bearing' : null, 'Heard'].filter(Boolean).map((c) => h('th', { scope: 'col' }, c)))),
      h('tbody', {}, ...rows.map(({ p, d }) => h('tr', { class: M.selected === p.callsign ? 'sel' : null },
        h('td', {}, h('button', { class: 'linkish call', type: 'button', title: `Show ${p.callsign} on the map${p.comment ? `: ${p.comment}` : ''}`, onclick: () => pick(p) }, p.callsign)),
        own ? h('td', { title: fmtUnits(d, M.units === 'mi' ? 'km' : 'mi') }, fmtUnits(d)) : null,
        own ? h('td', {}, `${Math.round(bearingDeg(own, p))}° ${COMPASS[Math.round(bearingDeg(own, p) / 22.5) % 16]}`) : null,
        h('td', {}, agoSpan(p.receivedAt))))))
    : h('p', { class: 'muted empty-note' }, 'No positions heard yet. Stations appear here when they send their position.'));
}

function renderMap(main) {
  if (M.root && main.contains(M.root)) {
    drawMap();
    return;
  }
  const btn = (label, title, onclick) => h('button', { class: 'btn', type: 'button', title, 'aria-label': title, onclick }, label);
  M.canvas = h('canvas', { class: 'map-canvas', 'aria-hidden': 'true' });
  M.svg = svgEl('svg', { class: 'map-svg', tabindex: 0, role: 'img', 'aria-label': 'Map of station positions. Drag to move, wheel or plus and minus to zoom.' });
  M.hint = h('div', { class: 'map-hint', hidden: true });
  M.wrap = h('div', { class: 'map-wrap' }, M.canvas, M.svg, M.hint,
    h('div', { class: 'map-attr' }, '© ',
      h('a', { href: 'https://www.openstreetmap.org/copyright', onclick: (e) => { e.preventDefault(); openLink('https://www.openstreetmap.org/copyright'); } }, 'OpenStreetMap'),
      ', Protomaps'));
  M.dlBox = h('section', { class: 'map-dl', hidden: true, 'aria-label': 'Offline maps' });
  M.list = h('div', { class: 'map-list' });
  M.root = h('div', { class: 'mapview' },
    h('div', { class: 'pane-head' }, h('h1', {}, 'Map'),
      h('span', { class: 'map-tools' },
        (M.dlBtn = h('button', { class: 'btn', type: 'button', title: 'Download maps that work with no internet, or delete them', 'aria-pressed': 'false',
          onclick: () => { Dl.open = !Dl.open; drawMapDl(); drawMap(); } }, 'Offline maps')),
        h('select', { class: 'field', 'aria-label': 'Distance units', onchange: (e) => {
          M.units = e.target.value;
          try { localStorage.setItem('aether.mapUnits', M.units); } catch { /* not kept */ }
          drawMap();
        } }, ...[['mi', 'Miles'], ['km', 'Kilometres']].map(([v, l]) => h('option', { value: v, selected: M.units === v ? true : null }, l))),
        btn('Fit', 'Show every station', () => { M.fitted = false; drawMap(); }),
        btn('+', 'Zoom in', () => mapZoom(2)),
        btn('−', 'Zoom out', () => mapZoom(0.5)))),
    h('div', { class: 'map-body' }, M.wrap, h('div', { class: 'map-side' }, M.dlBox, M.list)));
  main.replaceChildren(M.root);
  drawMapDl();
  if (!Base.maps) loadMaps();

  M.svg.addEventListener('wheel', (e) => {
    e.preventDefault();
    const r = M.svg.getBoundingClientRect();
    mapZoom(e.deltaY < 0 ? 1.25 : 0.8, e.clientX - r.left, e.clientY - r.top);
  }, { passive: false });
  M.svg.addEventListener('pointerdown', (e) => {
    M.drag = { x: e.clientX, y: e.clientY, cx: M.cx, cy: M.cy };
    M.svg.setPointerCapture(e.pointerId);
  });
  M.svg.addEventListener('pointermove', (e) => {
    if (!M.drag) return;
    M.cx = M.drag.cx - (e.clientX - M.drag.x) / M.k;
    M.cy = M.drag.cy - (e.clientY - M.drag.y) / M.k;
    drawMap();
  });
  const end = () => { M.drag = null; };
  M.svg.addEventListener('pointerup', end);
  M.svg.addEventListener('pointercancel', end);
  M.svg.addEventListener('dblclick', (e) => {
    const r = M.svg.getBoundingClientRect();
    mapZoom(2, e.clientX - r.left, e.clientY - r.top);
  });
  M.svg.addEventListener('keydown', (e) => {
    const step = 60 / M.k;
    const keys = { ArrowLeft: [-step, 0], ArrowRight: [step, 0], ArrowUp: [0, -step], ArrowDown: [0, step] };
    if (keys[e.key]) {
      M.cx += keys[e.key][0];
      M.cy += keys[e.key][1];
      drawMap();
    } else if (e.key === '+' || e.key === '=') mapZoom(2);
    else if (e.key === '-') mapZoom(0.5);
    else if (e.key === '0') { M.fitted = false; drawMap(); } else return;
    e.preventDefault();
  });
  new ResizeObserver(() => drawMap()).observe(M.wrap);
  drawMap();
}

// ---------------------------------------------------------------- diagnostics
// Radio test: record everything on every port, add markers, then hand the
// summary (paste) and bundle (upload) to the developer.
const UPLOAD_URL = 'https://github.com/KK4ODA/aether-dv/upload/test-results/bundles';
const Test = { status: { running: false }, result: null, error: '', busy: false };
const QUICK_MARKS = ['Keyed voice', 'Voice ended', 'Changed a radio setting', 'Something went wrong'];

async function loadTestStatus() {
  try {
    Test.status = await Engine.call('diag.testStatus');
  } catch {
    Test.status = { running: false };
  }
}

setInterval(() => {
  if (S.connected && S.view === 'diagnostics' && Test.status.running) render();
}, 1000);

async function testCall(method, params) {
  Test.error = '';
  Test.busy = true;
  render();
  try {
    return await Engine.call(method, params);
  } catch (e) {
    Test.error = e.message;
    return null;
  } finally {
    Test.busy = false;
    render();
  }
}

// Hand a bundle to the developer in one click: show the file (highlighted)
// in the file manager, put its full path on the clipboard for the browser's
// file picker, and open the upload page. Returns what to tell the operator.
async function sendToDeveloper(path) {
  const tauri = window.__TAURI__ && window.__TAURI__.core;
  let shown = false;
  if (tauri) {
    try {
      await tauri.invoke('reveal_bundle', { path });
      shown = true;
    } catch {
      // still open the upload page; the path is shown on the card
    }
  }
  const copied = await copyText(path);
  openLink(UPLOAD_URL);
  const pick = copied
    ? 'click "choose your files", press Ctrl+V, then Enter'
    : `click "choose your files" and pick ${path}`;
  return shown
    ? `Your file is highlighted in the folder that opened. Drag it onto the upload page in your browser (or ${pick}), then click Commit changes.`
    : `On the upload page in your browser, ${pick}, then click Commit changes.`;
}

async function copyText(text, area) {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    if (area) {
      area.focus();
      area.select();
      try {
        return document.execCommand('copy');
      } catch {
        return false;
      }
    }
    return false;
  }
}

function testCard(state) {
  if (state === 'idle') {
    const what = h('input', { id: 'test-what', placeholder: 'What are you testing? (e.g. simplex, IC-9700 to ID-52 PLUS)', autocomplete: 'off' });
    const start = async () => {
      const r = await testCall('diag.testStart', { description: what.value });
      if (r) Test.status = r;
    };
    what.addEventListener('keydown', (e) => { if (e.key === 'Enter') start(); });
    return h('section', { class: 'testcard', 'aria-labelledby': 'test-h' },
      h('h2', { id: 'test-h' }, 'Radio test'),
      h('p', { class: 'muted' }, 'Records everything on every port: data, CI-V and timing. Mark what you do as you go, then send the summary.'),
      h('div', { class: 'test-row' }, what, h('button', { class: 'btn primary', id: 'test-start', onclick: start }, 'Start test')),
      h('p', { class: 'error-text', id: 'test-err', role: 'alert' }));
  }
  if (state === 'running') {
    const note = h('input', { id: 'test-note', placeholder: 'What just happened?', autocomplete: 'off' });
    const mark = async (text) => {
      const r = await testCall('diag.testMark', { text });
      if (r) {
        Test.status.markers = [...(Test.status.markers || []), r];
        note.value = '';
      }
    };
    note.addEventListener('keydown', (e) => { if (e.key === 'Enter' && note.value.trim()) mark(note.value); });
    return h('section', { class: 'testcard running', 'aria-labelledby': 'test-h' },
      h('h2', { id: 'test-h' }, h('span', { class: 'rec', 'aria-hidden': 'true' }), 'Recording ', h('span', { id: 'test-elapsed' })),
      h('p', { class: 'muted', id: 'test-desc' }),
      h('div', { class: 'test-row' }, ...QUICK_MARKS.map((m) => h('button', { class: 'btn', onclick: () => mark(m) }, m))),
      h('div', { class: 'test-row' }, note, h('button', { class: 'btn', onclick: () => note.value.trim() && mark(note.value) }, 'Add marker')),
      h('ol', { class: 'marks', id: 'test-marks', 'aria-label': 'Markers' }),
      h('div', { class: 'test-row' }, h('button', {
        class: 'btn primary', id: 'test-finish', onclick: async () => {
          const r = await testCall('diag.testFinish');
          if (r) {
            Test.result = r;
            Test.status = { running: false };
          }
        },
      }, 'Finish test')),
      h('p', { class: 'error-text', id: 'test-err', role: 'alert' }));
  }
  const r = Test.result;
  const area = h('textarea', { class: 'summary', readonly: '', rows: 8, 'aria-label': 'Test summary' });
  area.value = r.summary;
  const copied = h('span', { class: 'muted', role: 'status' });
  const sent = h('p', { class: 'muted', role: 'status' });
  return h('section', { class: 'testcard done', 'aria-labelledby': 'test-h' },
    h('h2', { id: 'test-h' }, 'Test saved'),
    h('ol', { class: 'steps' },
      h('li', {}, h('button', {
        class: 'btn primary', onclick: async () => {
          copied.textContent = (await copyText(r.summary, area)) ? ' Copied. Paste it into the chat with Claude.' : ' Select the text below and copy it.';
        },
      }, 'Copy summary'), copied),
      h('li', {}, 'Only if asked for the full recording: ',
        h('button', { class: 'btn', onclick: async () => { sent.textContent = await sendToDeveloper(r.path); } }, 'Send to the developer'),
        sent)),
    h('p', { class: 'muted' }, `${r.path} (${Math.max(1, Math.round(r.bytes / 1024))} kB)`),
    area,
    h('div', { class: 'test-row' }, h('button', { class: 'btn quiet', onclick: () => { Test.result = null; render(); } }, 'Start another test')),
    h('p', { class: 'error-text', id: 'test-err', role: 'alert' }));
}

function updateTestCard(card) {
  const err = $('#test-err', card);
  if (err) err.textContent = Test.error;
  for (const b of card.querySelectorAll('button')) b.disabled = Test.busy;
  if (!Test.status.running) return;
  const secs = Math.max(0, Math.round((Date.now() - Test.status.startedAt) / 1000));
  $('#test-elapsed', card).textContent = `${Math.floor(secs / 60)}:${String(secs % 60).padStart(2, '0')}`;
  $('#test-desc', card).textContent = Test.status.description || 'No description';
  const marks = Test.status.markers || [];
  const list = $('#test-marks', card);
  if (list.childElementCount !== marks.length) {
    list.replaceChildren(...marks.map((m) => h('li', {}, h('time', {}, hms(m.at)), ' ', m.text)));
  }
}

// Credits: Aether DV speaks the D-RATS protocol and builds on its work.
function aboutSection() {
  const link = (url, text) => h('a', { href: url, onclick: (e) => { e.preventDefault(); openLink(url); } }, text);
  return h('section', { class: 'about', 'aria-labelledby': 'about-h' },
    h('h2', { id: 'about-h' }, 'About'),
    h('p', {}, 'Aether DV speaks the D-RATS protocol, so it works alongside D-RATS stations and ratflectors. ',
      link('https://github.com/ham-radio-software/D-Rats', 'D-RATS'),
      ' was created by Dan Smith KK7DS, revived by Maurizio Andreotti IZ2LXI, and is maintained by John Malmberg WB8TYW and the ham-radio-software community. Thank you.'),
    h('p', { class: 'muted' }, 'Free software under the GPL-3.0-or-later licence. ',
      link('https://github.com/KK4ODA/aether-dv#acknowledgements', 'Full acknowledgements')));
}

function renderDiagnostics(main) {
  let view = $('.diag', main);
  if (!view) {
    view = h('div', { class: 'xfer diag', style: 'grid-template-rows: auto auto 1fr auto' },
      h('div', { class: 'pane-head', id: 'diag-head', style: 'height:auto; flex-wrap:wrap; padding-block:var(--s3)' }),
      h('div', { id: 'diag-test' }),
      h('div', { class: 'tablewrap' }, h('table', { class: 'grid' },
        h('thead', {}, h('tr', {}, ...['Time', 'Level', 'Port', 'Event'].map((c) => h('th', { scope: 'col' }, c)))),
        h('tbody', { id: 'diag-events' }))),
      aboutSection());
    main.replaceChildren(view);
  }
  const out = h('p', { class: 'muted', role: 'status' });
  const act = (label, method, params) => h('button', {
    class: 'btn', onclick: async () => {
      try {
        const r = await Engine.call(method, params);
        if (r.path && method === 'diag.supportBundle') {
          const how = h('span', {});
          out.replaceChildren(`${label}: ${r.path} `,
            h('button', { class: 'btn', onclick: async () => { how.textContent = ` ${await sendToDeveloper(r.path)}`; } }, 'Send to the developer'), how);
          return;
        }
        out.textContent = r.path ? `${label}: ${r.path}` : `${label}: done`;
      } catch (e) {
        out.textContent = e.message;
      }
    },
  }, label);
  const about = Shell.info
    ? h('span', { class: 'muted' }, `Aether DV ${Shell.info.version}`,
      Shell.info.updatesConfigured
        ? [' · ', h('button', { class: 'btn quiet', onclick: () => Shell.check(false) }, Shell.state === 'checking' ? 'Checking…' : 'Check for updates'),
          Shell.state === 'none' ? ' You have the latest version.' : '',
          Shell.state === 'error' && !Shell.update ? h('span', { class: 'error-text' }, ` ${Shell.message}`) : '']
        : ' · this build cannot update itself (no release key)',
      Shell.info.engineStartedHere
        ? [' · ', h('button', {
          class: 'btn quiet',
          title: 'Stop the engine and choose another radio configuration',
          onclick: () => Shell.stopEngine(),
        }, 'Switch configuration…')]
        : '')
    : null;
  const head = $('#diag-head', view);
  if (!head.contains(document.activeElement)) {
    fill(head, ...[h('h1', {}, 'Diagnostics'), about,
      ...S.ports.filter((p) => p.route && p.route.via === 'repeater' && p.route.civRoute).map((p) => act(`Check access to ${p.route.repeater}`, 'diag.repeaterCheck', { id: p.id })),
      act('Write support bundle', 'diag.supportBundle', { includeCaptures: true }), out].filter(Boolean));
  }
  const state = Test.result ? 'done' : Test.status.running ? 'running' : 'idle';
  const slot = $('#diag-test', view);
  if (slot.dataset.state !== state) {
    slot.dataset.state = state;
    slot.replaceChildren(testCard(state));
    const first = $('#test-note', slot) || $('#test-what', slot);
    if (first && state !== 'done') first.focus();
  }
  updateTestCard(slot.firstChild);
  $('#diag-events', view).replaceChildren(...S.events.slice().reverse().map((e) => h('tr', {}, h('td', {}, hms(e.at)),
    h('td', {}, e.level === 'warn' || e.level === 'error' ? h('span', { class: 'st fail' }, e.level) : e.level),
    h('td', {}, e.portId || ''), h('td', { style: 'white-space:normal' }, e.message))));
}

// ---------------------------------------------------------------- radio setup
// Guides are data (radio-guides.json), maintained from operators' reports
// (docs/radio-guides.md). Every string is shown as text; links open in the
// system browser.
const Guides = { data: null, error: '', sel: null, open: new Set(['icom']) };

async function loadGuides() {
  if (Guides.data || Guides.error) return;
  try {
    const r = await fetch('radio-guides.json', { cache: 'no-store' });
    Guides.data = await r.json();
  } catch (e) {
    Guides.error = `Radio guides could not be loaded: ${e.message}`;
  }
  render();
}

function openLink(url) {
  const t = window.__TAURI__ && window.__TAURI__.core;
  if (t) t.invoke('open_link', { url }).catch((e) => alert(String(e)));
  else window.open(url, '_blank', 'noopener');
}

const GUIDE_STATUS = {
  documented: ['unknown', 'From manuals only'],
  reported: ['pending', 'Reported working'],
  tested: ['ok', 'Tested with Aether DV'],
};

function findRadio(id) {
  for (const b of (Guides.data && Guides.data.brands) || []) {
    const r = b.radios.find((x) => x.id === id);
    if (r) return [b, r];
  }
  return [null, null];
}

// ---------------------------------------------------------------- log
// The station's traffic for a period, from the engine's record
// (log.entries), and the ICS-309 Communications Log saved from it
// (log.export). The form fields are kept on this computer.
let LogView = null;
const LOG_FORM_KEY = 'aether.log.form';
const LOG_RANGES = [
  ['today', 'Today since midnight'],
  ['12h', 'Last 12 hours'],
  ['24h', 'Last 24 hours'],
  ['custom', 'From and to'],
];
// States shown next to a row; the usual outcome (transmitted, received) shows nothing.
const LOG_STATES = {
  delivered: ['ok', 'Delivered'], handed_off: ['ok', 'Handed off'], queued: ['pending', 'Not sent yet'],
  sending: ['pending', 'Sending'], offering: ['pending', 'Offering'], opening: ['pending', 'Opening'],
  unconfirmed: ['unknown', 'Unconfirmed'], failed: ['fail', 'Failed'], expired: ['fail', 'Expired'], cancelled: ['fail', 'Cancelled'],
};

function localInput(ms) {
  const d = new Date(ms);
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

// The chosen period in Unix ms, or an error in words.
function logPeriod(V) {
  const now = Date.now();
  if (V.range === 'today') {
    const d = new Date(now);
    d.setHours(0, 0, 0, 0);
    return { from: d.getTime(), to: now + 1000 };
  }
  if (V.range === '12h') return { from: now - 12 * 3600e3, to: now + 1000 };
  if (V.range === '24h') return { from: now - 24 * 3600e3, to: now + 1000 };
  const from = new Date(V.from).getTime();
  const to = new Date(V.to).getTime();
  if (Number.isNaN(from) || Number.isNaN(to)) return { err: 'Enter a start and an end.' };
  if (to <= from) return { err: 'The end must be after the start.' };
  return { from, to };
}

function renderLog(main) {
  if (LogView && main.contains(LogView.el)) {
    if (LogView.connected !== S.connected) {
      drawLogFilters();
      drawLogForm();
      logLoad();
    } else if (S.connected && LogView.range !== 'custom' && Date.now() - LogView.loadedAt > 5000) {
      // New traffic shows up in a rolling period without a click.
      clearTimeout(LogView.timer);
      LogView.timer = setTimeout(logLoad, 1000);
    }
    return;
  }
  const kept = loadPref(LOG_FORM_KEY, {});
  const now = Date.now();
  LogView = {
    range: 'today', from: localInput(now - 12 * 3600e3), to: localInput(now + 60e3), port: '', positions: false,
    rows: [], truncated: false, err: '', loadedAt: 0, timer: null, connected: null,
    form: { incident: kept.incident || '', operator: kept.operator || '', preparedBy: kept.preparedBy || '' },
    saving: false, saveErr: '', saved: null,
  };
  LogView.filters = h('div', { class: 'log-filters' });
  LogView.table = h('div', { class: 'log-table' });
  LogView.formEl = h('div', { class: 'posform log-form' });
  LogView.el = h('div', { class: 'doc logview' },
    h('div', { class: 'doc-head' }, h('h1', {}, 'Log')),
    h('p', { class: 'lede' }, 'Your station\'s traffic in a period: chat, status, messages, and files, sent and received, from the engine\'s record. Save it as an ICS-309 Communications Log to print or hand over.'),
    LogView.filters, LogView.table, LogView.formEl);
  drawLogFilters();
  drawLogForm();
  logLoad();
  main.replaceChildren(LogView.el);
  main.scrollTop = 0;
}

function drawLogFilters() {
  const V = LogView;
  V.connected = S.connected;
  if (!S.connected) {
    V.filters.replaceChildren(h('p', { class: 'muted' }, 'Connect to the engine to see the log.'));
    return;
  }
  const change = (k) => (e) => {
    V[k] = e.target.type === 'checkbox' ? e.target.checked : e.target.value;
    if (k === 'range') drawLogFilters();
    logLoad();
  };
  const ports = S.ports.map((p) => h('option', { value: p.id, selected: V.port === p.id ? true : null }, p.name || p.id));
  fill(V.filters,
    h('label', { class: 'lf' }, h('span', {}, 'Period'),
      h('select', { class: 'field', id: 'log-range', onchange: change('range') },
        ...LOG_RANGES.map(([v, w]) => h('option', { value: v, selected: V.range === v ? true : null }, w)))),
    V.range === 'custom' ? [
      h('label', { class: 'lf' }, h('span', {}, 'From'), h('input', { class: 'field', type: 'datetime-local', id: 'log-from', value: V.from, onchange: change('from') })),
      h('label', { class: 'lf' }, h('span', {}, 'To'), h('input', { class: 'field', type: 'datetime-local', id: 'log-to', value: V.to, onchange: change('to') })),
    ] : null,
    h('label', { class: 'lf' }, h('span', {}, 'Port'),
      h('select', { class: 'field', id: 'log-port', onchange: change('port') },
        h('option', { value: '', selected: V.port ? null : true }, 'All ports'), ...ports)),
    h('label', { class: 'lf check' }, h('input', { type: 'checkbox', id: 'log-pos', checked: V.positions ? true : null, onchange: change('positions') }), ' Include position reports'),
    h('button', { class: 'btn quiet', type: 'button', onclick: logLoad }, 'Refresh'));
}

async function logLoad() {
  const V = LogView;
  if (!V || !S.connected) {
    if (V) drawLogTable();
    return;
  }
  clearTimeout(V.timer);
  const p = logPeriod(V);
  V.loadedAt = Date.now();
  if (p.err) {
    V.err = p.err;
    V.rows = [];
    drawLogTable();
    return;
  }
  try {
    const r = await Engine.call('log.entries', { from: p.from, to: p.to, port: V.port || null, positions: V.positions });
    if (LogView !== V) return;
    V.rows = r.rows;
    V.truncated = r.truncated;
    V.limit = r.limit;
    V.span = p;
    V.err = '';
  } catch (e) {
    V.err = e.message.charAt(0).toUpperCase() + e.message.slice(1);
    V.rows = [];
  }
  drawLogTable();
}

function logTime(at, multiDay) {
  const d = new Date(at);
  return multiDay ? `${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${hms(at)}` : hms(at);
}

function drawLogTable() {
  const V = LogView;
  if (!S.connected) {
    V.table.replaceChildren();
    return;
  }
  if (V.err) {
    V.table.replaceChildren(h('p', { class: 'error-text', role: 'alert' }, V.err));
    return;
  }
  const n = V.rows.length;
  if (!n) {
    V.table.replaceChildren(h('p', { class: 'empty' }, 'No traffic in this period.'));
    return;
  }
  const span = V.span || logPeriod(V);
  const multiDay = new Date(span.from).toDateString() !== new Date(span.to - 1001).toDateString();
  const count = h('p', { class: 'muted log-count', role: 'status' },
    V.truncated ? `Showing the first ${V.limit} entries. Choose a shorter period to see the rest.`
      : `${n} ${n === 1 ? 'entry' : 'entries'}.`);
  const portName = (id) => { const p = S.ports.find((x) => x.id === id); return p ? p.name : id || ''; };
  V.table.replaceChildren(count, h('div', { class: 'tablewrap' }, h('table', { class: 'grid' },
    h('thead', {}, h('tr', {}, ...['Time', 'From', 'To', 'Msg #', 'Message', 'Port'].map((c) => h('th', { scope: 'col' }, c)))),
    h('tbody', {}, ...V.rows.map((r) => {
      const st = LOG_STATES[r.state];
      return h('tr', {},
        h('td', { class: 't' }, logTime(r.at, multiDay)),
        h('td', { class: `call${r.from === S.me ? ' own' : ''}` }, r.from),
        h('td', { class: `call${r.to === S.me ? ' own' : ''}` }, r.to),
        h('td', { class: 'mid' }, r.msgNo || ''),
        h('td', { class: 'msg' }, r.text, st ? [' ', h('span', { class: `st ${st[0]}` }, st[1])] : null),
        h('td', {}, portName(r.port)));
    })))));
}

function drawLogForm() {
  const V = LogView;
  if (!S.connected) {
    V.formEl.replaceChildren();
    return;
  }
  const F = V.form;
  const field = (id, label, k, hint, attrs = {}) => h('div', { class: 'prow' },
    h('label', { for: id }, label),
    h('div', { class: 'pctl' }, h('input', {
      class: 'field', id, value: F[k], autocomplete: 'off', maxlength: 120,
      oninput: (e) => {
        F[k] = e.target.value;
        try { localStorage.setItem(LOG_FORM_KEY, JSON.stringify(F)); } catch { /* not kept */ }
      }, ...attrs,
    }), hint ? h('p', { class: 'muted hint' }, hint) : null));
  const tauri = window.__TAURI__ && window.__TAURI__.core;
  const file = (label, path) => h('li', {}, h('span', { class: 'muted' }, `${label}: `), h('span', { class: 'path' }, path), tauri ? [' ', showFileButton(path)] : null);
  V.formEl.replaceChildren(h('fieldset', {}, h('legend', {}, 'ICS-309'),
    field('log-incident', 'Incident name', 'incident', null, { placeholder: 'Required' }),
    field('log-operator', 'Radio operator name', 'operator', `Your call sign, ${S.me}, goes next to it and in Station ID.`),
    field('log-prepared', 'Prepared by', 'preparedBy', 'Name and call sign.'),
    h('div', { class: 'pos-actions' },
      h('button', { class: 'btn primary', type: 'button', disabled: V.saving ? true : null, onclick: logSave }, 'Save ICS-309'),
      h('p', { class: 'muted hint' }, 'Saves the entries above as a page to print and as a CSV file for a spreadsheet, in the Logs folder.')),
    V.saveErr ? h('p', { class: 'error-text', role: 'alert' }, V.saveErr) : null,
    V.saved ? h('div', { class: 'log-saved', role: 'status' },
      h('p', { class: 'ok-text' }, `Saved ${V.saved.rows} ${V.saved.rows === 1 ? 'entry' : 'entries'}${V.saved.truncated ? `, the first ${V.limit || 5000} of the period` : ''}.`),
      h('ul', {}, file('Page to print', V.saved.html), file('Spreadsheet', V.saved.csv))) : null));
}

async function logSave() {
  const V = LogView;
  const F = V.form;
  V.saveErr = '';
  V.saved = null;
  const p = logPeriod(V);
  if (p.err) V.saveErr = p.err;
  else if (!F.incident.trim()) V.saveErr = 'Enter the incident name.';
  if (V.saveErr) {
    drawLogForm();
    return;
  }
  V.saving = true;
  drawLogForm();
  try {
    V.saved = await Engine.call('log.export', {
      from: p.from, to: p.to, port: V.port || null, positions: V.positions,
      incident: F.incident, operatorName: F.operator, preparedBy: F.preparedBy,
      utcOffsetMin: -new Date().getTimezoneOffset(),
    });
  } catch (e) {
    V.saveErr = e.message.charAt(0).toUpperCase() + e.message.slice(1);
  }
  V.saving = false;
  if (LogView === V) drawLogForm();
}

// ---------------------------------------------------------------- ratflectors
// Ratflectors added here are kept by the engine (ratflectors.add/edit/
// remove/setEnabled); those in the configuration file are listed, not
// edited. A disabled one has no port, so it comes from ratflectors.list.
// docs/ratflectors.md has the same guide at more length.
let RflView = null;

// From the D-RATS project's ratflectors.yml (2026-12-09). It does not say
// which servers are up.
const PUBLIC_RFL = [
  ['sewx', 'sewx.ratflector.com', 'Southeastern Weather Net'],
  ['k3pdr', 'k3pdr.dstargateway.org', 'Philadelphia Digital Radio Association'],
  ['StTammany', 'sttammany.ratflector.com', 'St Tammany, Louisiana'],
  ['pldares', 'pldares.ratflector.com', 'Paulding County ARES, West Metro Atlanta'],
  ['gaares', 'gaares.ratflector.com', 'Georgia ARES'],
  ['gwinnettares', 'gwinnettares.ratflector.com', 'Gwinnett County ARES, NE Metro Atlanta'],
  ['ae5he', 'ae5he.ham-radio-op.net', 'El Paso, Texas'],
];

function renderRatflectors(main) {
  if (RflView && main.contains(RflView.el)) {
    if (RflView.connected !== S.connected) {
      drawRflForms();
      rflLoad();
    }
    drawRflList();
    return;
  }
  RflView = { add: { name: '', host: '', port: '9000', password: '' }, edit: null, err: '', msg: '', busy: false, apps: [] };
  RflView.list = h('div', { class: 'rfl-list' });
  RflView.forms = h('div', { class: 'posform' });
  RflView.el = h('div', { class: 'doc rflview' },
    h('div', { class: 'doc-head' }, h('h1', {}, 'Ratflectors')),
    h('p', { class: 'lede' }, 'A ratflector relays D-RATS traffic between stations over the internet. Every station connected to one hears every other, as on a shared radio channel, and nothing is stored for stations that are not connected.'),
    RflView.list, RflView.forms, rflGuide());
  drawRflList();
  drawRflForms();
  rflLoad();
  main.replaceChildren(RflView.el);
  main.scrollTop = 0;
}

// The ratflectors added in the app, including disabled ones.
async function rflLoad() {
  if (!S.connected || !RflView) return;
  try {
    RflView.apps = await Engine.call('ratflectors.list', {});
  } catch (e) {
    RflView.apps = [];
  }
  drawRflList();
}

// Rows for the list: every ratflector port, then the app's ratflectors
// that have no port (disabled, or kept off by a name clash).
function rflRows() {
  const rows = S.ports.filter((p) => p.kind === 'ratflector');
  for (const a of RflView.apps || []) {
    if (a.running) continue;
    rows.push({ id: a.id, name: a.name, address: a.address, login: a.login, source: 'app', off: true, enabled: a.enabled });
  }
  // By name, so a row keeps its place when it is disabled or enabled.
  return rows.sort((x, y) => x.name.localeCompare(y.name));
}

function drawRflList() {
  const V = RflView;
  if (!S.connected) {
    V.list.replaceChildren(h('p', { class: 'muted' }, 'Connect to the engine to see, add or change ratflectors. The guide below works without it.'));
    return;
  }
  const rfls = rflRows();
  if (!rfls.length) {
    V.list.replaceChildren(h('p', { class: 'muted' }, 'No ratflectors yet. Add one below.'));
    return;
  }
  V.list.replaceChildren(h('div', { class: 'tablewrap' }, h('table', { class: 'grid' },
    h('thead', {}, h('tr', {}, ...['Name', 'Address', 'Login', 'State', 'Set up in', ''].map((c) => h('th', { scope: 'col' }, c)))),
    h('tbody', {}, ...rfls.map((p) => {
      const word = PORT_WORDS[p.state] || p.state;
      const down = ['lost', 'auth_failed', 'backoff'].includes(p.state);
      const mine = p.source === 'app';
      const state = !p.off ? (down ? h('span', { class: 'st fail' }, p.detail ? `${word}: ${p.detail}` : word) : word)
        : p.enabled ? h('span', { class: 'st fail', title: 'A port in the configuration file has this name. Remove this one, or rename the port in the file.' }, 'Not started: name in use')
          : h('span', { class: 'faint' }, 'Disabled');
      const btn = (label, fn) => h('button', { class: 'btn quiet', type: 'button', 'aria-label': `${label} ${p.name}`, disabled: RflView.busy ? true : null, onclick: () => fn(p) }, label);
      return h('tr', { class: p.off && !p.enabled ? 'rfl-off' : null },
        h('td', {}, p.name),
        h('td', { class: 'addr' }, p.address || ''),
        h('td', {}, p.login ? 'Password' : 'None'),
        h('td', { title: p.detail || '' }, state),
        h('td', {}, mine ? 'This app' : 'Configuration file'),
        h('td', {}, mine ? h('span', { class: 'acts' },
          p.off && !p.enabled ? btn('Enable', (x) => rflSetEnabled(x, true)) : btn('Disable', (x) => rflSetEnabled(x, false)),
          btn('Edit', rflStartEdit),
          btn('Remove', rflRemove),
        ) : h('span', { class: 'faint', title: 'Change it in the configuration file, then restart the engine.' }, 'Edit in the file')));
    })))));
}

function drawRflForms() {
  const V = RflView;
  V.connected = S.connected;
  if (!S.connected) {
    V.forms.replaceChildren();
    return;
  }
  const focusId = document.activeElement && document.activeElement.id;
  const field = (id, label, control, hint) => h('div', { class: 'prow' },
    h('label', { for: id }, label), h('div', { class: 'pctl' }, control, hint ? h('p', { class: 'muted hint' }, hint) : null));
  const input = (obj, id, k, attrs = {}) => h('input', {
    class: 'field', id, value: obj[k], autocomplete: 'off', spellcheck: 'false',
    oninput: (e) => { obj[k] = e.target.value; V.err = ''; }, ...attrs,
  });
  const kids = [];
  if (V.err) kids.push(h('p', { class: 'error-text', role: 'alert' }, V.err));
  if (V.msg) kids.push(h('p', { class: 'ok-text', role: 'status' }, V.msg));

  const E = V.edit;
  if (E) {
    const p = rflRows().find((x) => x.id === E.id);
    const off = p && p.off;
    kids.push(h('fieldset', {}, h('legend', {}, `Change ${E.id}`),
      field('rfl-e-host', 'Host', input(E, 'rfl-e-host', 'host')),
      field('rfl-e-port', 'Port', input(E, 'rfl-e-port', 'port', { inputmode: 'numeric', style: 'max-width:110px' })),
      field('rfl-e-pw', 'Password', input(E, 'rfl-e-pw', 'password', {
        type: 'password', disabled: E.clear ? true : null,
        placeholder: p && p.login ? 'Leave empty to keep the current one' : 'Only if the operator gave you one',
      }), p && p.login ? h('label', { class: 'radio' }, h('input', {
        type: 'checkbox', id: 'rfl-e-clear', checked: E.clear ? true : null,
        onchange: (e) => { E.clear = e.target.checked; drawRflForms(); },
      }), ' Remove the password') : null),
      h('div', { class: 'pos-actions' },
        h('button', { class: 'btn primary', type: 'button', disabled: V.busy ? true : null, onclick: rflSaveEdit }, off ? 'Save' : 'Save and reconnect'),
        h('button', { class: 'btn quiet', type: 'button', onclick: () => { V.edit = null; V.err = ''; drawRflForms(); } }, 'Cancel'),
        h('p', { class: 'muted hint' }, off ? `${E.id} stays off until you enable it.` : `Saving reconnects ${E.id}. Transfers in progress on it are cancelled.`))));
  }

  const A = V.add;
  const pick = h('select', {
    class: 'field', id: 'rfl-public',
    onchange: (e) => {
      const r = PUBLIC_RFL.find(([n]) => n === e.target.value);
      if (r) Object.assign(A, { name: r[0], host: r[1], port: '9000', password: '' });
      V.err = '';
      drawRflForms();
    },
  }, h('option', { value: '' }, 'None: I will type the details'),
  ...PUBLIC_RFL.map(([n, host, who]) => h('option', { value: n, selected: A.host === host ? true : null }, `${n}: ${who}`)));
  kids.push(h('fieldset', {}, h('legend', {}, 'Add a ratflector'),
    field('rfl-public', 'Fill in a public one', pick, 'From the D-RATS project\'s list, which does not say which servers are up today.'),
    field('rfl-name', 'Name', input(A, 'rfl-name', 'name', { maxlength: 24, placeholder: 'club', style: 'max-width:220px' }),
      'What the app calls this port: on its plate and in chat.'),
    field('rfl-host', 'Host', h('span', { class: 'inline' }, input(A, 'rfl-host', 'host', { placeholder: 'ratflector.example.org' }),
      h('button', { class: 'btn quiet', type: 'button', onclick: () => { A.host = '127.0.0.1'; drawRflForms(); } }, 'This computer')),
    'Host name or IP address, without http:// or the port.'),
    field('rfl-port', 'Port', input(A, 'rfl-port', 'port', { inputmode: 'numeric', style: 'max-width:110px' }), 'Nearly always 9000.'),
    field('rfl-pw', 'Password', input(A, 'rfl-pw', 'password', { type: 'password', placeholder: 'Only if the operator gave you one', style: 'max-width:260px' }),
      'The user name sent is your call sign.'),
    h('div', { class: 'pos-actions' },
      h('button', { class: 'btn primary', type: 'button', disabled: V.busy ? true : null, onclick: rflAdd }, 'Add and connect'))));
  V.forms.replaceChildren(...kids);
  if (focusId && document.getElementById(focusId)) document.getElementById(focusId).focus();
}

// '' is the default 9000; anything else must be a whole number.
function rflPort(v) {
  const t = String(v).trim();
  if (!t) return 9000;
  return /^\d{1,5}$/.test(t) ? Number(t) : NaN;
}

async function rflCall(method, params, done) {
  const V = RflView;
  V.busy = true;
  V.err = '';
  V.msg = '';
  drawRflForms();
  try {
    const r = await Engine.call(method, params);
    done(r);
  } catch (e) {
    // Engine messages start in lower case.
    V.err = e.message.charAt(0).toUpperCase() + e.message.slice(1);
  }
  V.busy = false;
  drawRflForms();
  drawRflList();
  rflLoad();
}

function rflAdd() {
  const V = RflView;
  const A = V.add;
  const port = rflPort(A.port);
  if (Number.isNaN(port)) {
    V.err = 'The port must be a number, usually 9000.';
    drawRflForms();
    return;
  }
  rflCall('ratflectors.add', { name: A.name.trim(), host: A.host.trim(), tcpPort: port, password: A.password || null }, (r) => {
    V.msg = `Added ${r.id}. It is connecting now; its state is in the list above and on its plate at the top.`;
    V.add = { name: '', host: '', port: '9000', password: '' };
  });
}

function rflStartEdit(p) {
  const V = RflView;
  const m = /^\[?(.*?)\]?:(\d+)$/.exec(p.address || '');
  V.edit = { id: p.id, host: m ? m[1] : '', port: m ? m[2] : '9000', password: '', clear: false };
  V.err = '';
  V.msg = '';
  drawRflForms();
  const el = document.getElementById('rfl-e-host');
  if (el) el.focus();
}

function rflSaveEdit() {
  const V = RflView;
  const E = V.edit;
  const port = rflPort(E.port);
  if (Number.isNaN(port)) {
    V.err = 'The port must be a number, usually 9000.';
    drawRflForms();
    return;
  }
  const params = { id: E.id, host: E.host.trim(), tcpPort: port };
  if (E.clear) params.password = null;
  else if (E.password) params.password = E.password;
  const off = (rflRows().find((x) => x.id === E.id) || {}).off;
  rflCall('ratflectors.edit', params, (r) => {
    V.msg = off ? `Saved. ${r.id} stays off until you enable it.` : `Saved. ${r.id} is reconnecting with the new settings.`;
    V.edit = null;
  });
}

function rflSetEnabled(p, enabled) {
  if (!enabled) {
    const busy = [...S.transfers.values()].filter((t) => t.portId === p.id && !['done', 'failed', 'cancelled'].includes(t.state)).length;
    if (busy && !confirm(`Disable ${p.name}? ${busy === 1 ? 'A transfer is' : `${busy} transfers are`} in progress on it and will be cancelled.`)) return;
  }
  rflCall('ratflectors.setEnabled', { id: p.id, enabled }, (r) => {
    RflView.msg = enabled ? `Enabled ${r.id}. It is connecting now.` : `Disabled ${r.id}. Its settings are kept; click Enable to connect again.`;
  });
}

function rflRemove(p) {
  if (!confirm(`Remove ${p.name}? The app disconnects from it and forgets it. Transfers in progress on it are cancelled.`)) return;
  rflCall('ratflectors.remove', { id: p.id }, (r) => {
    RflView.msg = `Removed ${r.id}.`;
    if (RflView.edit && RflView.edit.id === r.id) RflView.edit = null;
  });
}

function rflGuide() {
  const code = (t) => h('code', {}, t);
  return h('section', { class: 'rfl-guide', 'aria-labelledby': 'rfl-guide-h' },
    h('h2', { id: 'rfl-guide-h' }, 'Public ratflectors'),
    h('p', {}, 'A public ratflector is open to any licensed station. Everything sent through it reaches everyone connected, so send nothing you would not say on the air. The D-RATS project lists these, all on port 9000:'),
    h('div', { class: 'tablewrap' }, h('table', { class: 'grid' },
      h('thead', {}, h('tr', {}, ...['Name', 'Host', 'Group'].map((c) => h('th', { scope: 'col' }, c)))),
      h('tbody', {}, ...PUBLIC_RFL.map(([n, host, who]) => h('tr', {}, h('td', {}, n), h('td', { class: 'addr' }, host), h('td', {}, who)))))),
    h('p', { class: 'muted' }, 'The list does not say which servers are up today. Several belong to ARES groups that carry real traffic on them: keep tests there to a few lines, a ping and one small file, and run long or repeated tests on a private ratflector.'),
    h('h2', {}, 'Private ratflectors'),
    h('p', {}, 'A private ratflector is one you run. Only the stations you tell about it connect, and it can require a password. The host to enter depends on where the stations are:'),
    h('div', { class: 'tablewrap' }, h('table', { class: 'grid wrap' },
      h('thead', {}, h('tr', {}, ...['Stations', 'Host', 'Also needed'].map((c) => h('th', { scope: 'col' }, c)))),
      h('tbody', {},
        h('tr', {}, h('td', {}, 'All on the computer running it'), h('td', { class: 'addr' }, '127.0.0.1'), h('td', {}, 'Nothing')),
        h('tr', {}, h('td', {}, 'On the same home or club network'), h('td', {}, 'That computer\'s local IP address (Windows: ', code('ipconfig'), ', the IPv4 Address line)'),
          h('td', {}, 'Allow it through that computer\'s firewall on private networks')),
        h('tr', {}, h('td', {}, 'Anywhere on the internet'), h('td', {}, 'Your public IP address or a dynamic DNS name'),
          h('td', {}, 'Forward TCP port 9000 on the router to that computer, and require passwords'))))),
    h('p', {}, h('b', {}, 'On Windows with D-RATS: '), 'D-RATS includes the legacy ratflector, the one D-RATS stations use. In the MSYS2 UCRT64 window run ',
      code('cd ~/D-Rats && ./d-rats_repeater.py'), '. On its Settings tab tick Accept incoming connections, keep Port at 9000 and click On. For passwords, tick Require Authentication and, under Edit Users, add one line per station: the call sign, a space and its password. Trust localhost lets stations on the same computer in without one.'),
    h('p', {}, h('b', {}, 'On Linux or a Raspberry Pi: '), 'Aether\'s own server, built from the source, runs with ', code('aetherdv-rfd --listen 0.0.0.0:9000'),
      '. Add ', code('--users users.txt'), ' (one call sign and password per line) to require passwords.'),
    h('p', { class: 'muted' }, 'A ratflector reachable from the internet without a password relays anything anyone sends, under your connection.'));
}

function renderRadios(main) {
  loadGuides();
  const d = Guides.data;
  const tree = h('ul', { class: 'gtree', role: 'tree', 'aria-label': 'Radios by brand' });
  const items = [];
  const select = (id) => { Guides.sel = id; render(); };
  for (const b of (d && d.brands) || []) {
    const open = Guides.open.has(b.id);
    const bi = h('li', { role: 'treeitem', 'aria-expanded': open ? 'true' : 'false', 'aria-selected': Guides.sel === b.id ? 'true' : 'false', tabindex: -1, 'data-id': b.id, class: 'gbrand' },
      h('span', { class: 'gtw', 'aria-hidden': 'true' }, open ? '▾' : '▸'), b.name, h('span', { class: 'faint' }, ` ${b.radios.length}`));
    bi.addEventListener('click', (e) => { e.stopPropagation(); if (open) Guides.open.delete(b.id); else Guides.open.add(b.id); Guides.sel = b.id; render(); });
    items.push(bi);
    if (open) {
      const grp = h('ul', { role: 'group' }, ...b.radios.map((r) => {
        const [c] = GUIDE_STATUS[r.status] || ['unknown'];
        const li = h('li', { role: 'treeitem', 'aria-selected': Guides.sel === r.id ? 'true' : 'false', tabindex: -1, 'data-id': r.id, class: 'gmodel' },
          r.name, h('span', { class: `st ${c}`, 'aria-hidden': 'true' }));
        li.addEventListener('click', (e) => { e.stopPropagation(); select(r.id); });
        items.push(li);
        return li;
      }));
      bi.append(grp);
    }
    tree.append(bi);
  }
  // Roving tabindex + arrow keys (WAI-ARIA tree pattern).
  const cur = items.find((i) => i.getAttribute('aria-selected') === 'true') || items[0];
  if (cur) cur.tabIndex = 0;
  tree.addEventListener('keydown', (e) => {
    const i = items.indexOf(document.activeElement);
    if (i < 0) return;
    const it = items[i];
    const id = it.dataset.id;
    const isBrand = it.classList.contains('gbrand');
    const move = (j) => { if (items[j]) { Guides.sel = items[j].dataset.id; render(); requestAnimationFrame(() => { const n = $(`.gtree [data-id="${CSS.escape(items[j].dataset.id)}"]`); if (n) n.focus(); }); } };
    if (e.key === 'ArrowDown') move(i + 1);
    else if (e.key === 'ArrowUp') move(i - 1);
    else if (e.key === 'ArrowRight' && isBrand && !Guides.open.has(id)) { Guides.open.add(id); render(); requestAnimationFrame(() => { const n = $(`.gtree [data-id="${id}"]`); if (n) n.focus(); }); }
    else if (e.key === 'ArrowLeft' && isBrand && Guides.open.has(id)) { Guides.open.delete(id); render(); requestAnimationFrame(() => { const n = $(`.gtree [data-id="${id}"]`); if (n) n.focus(); }); }
    else if (e.key === 'ArrowLeft' && !isBrand) { const b = d.brands.find((x) => x.radios.some((r) => r.id === id)); if (b) { Guides.sel = b.id; render(); requestAnimationFrame(() => { const n = $(`.gtree [data-id="${b.id}"]`); if (n) n.focus(); }); } }
    else return;
    e.preventDefault();
  });

  const [brand, radio] = findRadio(Guides.sel);
  const linkList = (links) => h('ul', { class: 'glinks' }, ...links.map((l) =>
    h('li', {}, h('span', { class: 'tag' }, l.kind), ' ',
      h('a', { href: l.url, rel: 'noopener', onclick: (e) => { e.preventDefault(); openLink(l.url); } }, l.title),
      h('span', { class: 'faint' }, ` ${new URL(l.url).hostname}`))));
  let detail;
  if (Guides.error) detail = h('p', { class: 'error-text' }, Guides.error);
  else if (!d) detail = h('p', { class: 'muted' }, 'Loading…');
  else if (!radio) {
    const b = d.brands.find((x) => x.id === Guides.sel);
    detail = h('div', {},
      h('h1', {}, b ? `${b.name} radios` : 'Radio setup'),
      h('p', { class: 'muted' }, 'Choose your radio on the left. These steps apply to every radio:'),
      h('ol', { class: 'gsteps' }, ...d.general.map((g) => h('li', {}, g))),
      h('h2', {}, 'How sure is this?'),
      h('dl', { class: 'gfacts' }, ...Object.entries(d.statusLevels).flatMap(([k, v]) => {
        const [c, w] = GUIDE_STATUS[k] || ['unknown', k];
        return [h('dt', {}, h('span', { class: `st ${c}` }, w)), h('dd', {}, v)];
      })),
      h('p', { class: 'faint' }, `Guides updated ${d.updated}. Tried a radio? Share what worked (menu settings, firmware, what you sent) with the project, and it will be added here.`));
  } else {
    const [c, w] = GUIDE_STATUS[radio.status] || ['unknown', radio.status];
    detail = h('div', {},
      h('div', { class: 'doc-head' }, h('h1', {}, `${brand.name} ${radio.name}`), h('span', { class: `st ${c}` }, w)),
      h('p', {}, radio.summary),
      h('dl', { class: 'gfacts' },
        h('dt', {}, 'DV slow data'), h('dd', {}, radio.slowData),
        h('dt', {}, 'DV Fast Data'), h('dd', {}, radio.fastData),
        h('dt', {}, 'Connection'), h('dd', {}, radio.connection),
        radio.profile ? [h('dt', {}, 'Aether profile'), h('dd', {}, h('code', {}, radio.profile))] : null),
      ...radio.steps.map((g) => [h('h2', {}, g.title), h('ol', { class: 'gsteps' }, ...g.items.map((x) => h('li', {}, x)))]),
      h('h2', {}, 'Links'),
      radio.links.length ? linkList(radio.links) : h('p', { class: 'faint' }, 'No links yet.'),
      h('h2', {}, `Field reports (${radio.reports.length})`),
      radio.reports.length ? h('ul', { class: 'greports' }, ...radio.reports.slice().sort((a, b) => (a.date < b.date ? 1 : -1)).map((r) =>
        h('li', {},
          h('div', { class: 'r1' }, h('b', {}, r.summary)),
          h('div', { class: 'faint' }, [r.date, r.reporter, r.source, r.software, r.firmware ? `firmware ${r.firmware}` : null].filter(Boolean).join(' · ')),
          r.setup ? h('div', {}, `Setup: ${r.setup}`) : null,
          r.worked && r.worked.length ? h('div', {}, h('span', { class: 'st ok' }, 'Worked'), ' ', r.worked.join('; ')) : null,
          r.problems && r.problems.length ? h('div', {}, h('span', { class: 'st fail' }, 'Problems'), ' ', r.problems.join('; ')) : null,
          r.url ? h('a', { href: r.url, rel: 'noopener', onclick: (e) => { e.preventDefault(); openLink(r.url); } }, 'Original post') : null)))
        : h('p', { class: 'faint' }, 'No reports yet. If you use this radio with Aether DV or D-RATS, share what worked.'));
  }
  main.replaceChildren(h('div', { class: 'guides' }, splitter('guidesList'),
    h('nav', { class: 'gnav', 'aria-label': 'Radio setup' }, h('div', { class: 'pane-head' }, h('h1', {}, 'Radio setup')), tree),
    h('section', { class: 'doc', 'aria-live': 'polite' }, detail)));
}

// ---------------------------------------------------------------- manual
// The user manual, manual.md, ships with the app and is shown here. It is
// written in a small Markdown subset: # to ### headings, paragraphs, - and 1.
// lists (one level of nesting), pipe tables, fenced code, `code`, **bold** and
// [links](url). Everything is built as DOM nodes; no HTML from the file is
// interpreted. The page is built once and kept, so its scroll position stays
// while the rest of the app re-renders.
const Manual = { text: null, error: null, loading: false, el: null };

function loadManual() {
  if (Manual.text != null || Manual.error || Manual.loading) return;
  Manual.loading = true;
  fetch('manual.md')
    .then((r) => {
      if (!r.ok) throw new Error(`HTTP ${r.status}`);
      return r.text();
    })
    .then((t) => { Manual.text = t; })
    .catch((e) => { Manual.error = `The manual could not be loaded (${e.message}). It is also at https://github.com/KK4ODA/aether-dv/blob/main/app/ui/manual.md`; })
    .finally(() => {
      Manual.loading = false;
      render();
    });
}

function mdSlug(s) {
  return s.toLowerCase().replace(/[`*]/g, '').replace(/[^a-z0-9 -]/g, '').trim().replace(/\s+/g, '-');
}

function mdInline(text) {
  const out = [];
  const re = /`([^`]+)`|\*\*(.+?)\*\*|\[([^\]]+)\]\(([^)\s]+)\)/g;
  let last = 0;
  let m;
  while ((m = re.exec(text))) {
    if (m.index > last) out.push(text.slice(last, m.index));
    if (m[1] != null) out.push(h('code', {}, m[1]));
    else if (m[2] != null) out.push(h('strong', {}, ...mdInline(m[2])));
    else out.push(h('a', { href: m[4] }, ...mdInline(m[3])));
    last = re.lastIndex;
  }
  if (last < text.length) out.push(text.slice(last));
  return out;
}

const MD_LIST = /^(\s*)([-*]|\d+\.) (.*)$/;

function mdRender(src) {
  const lines = src.replace(/\r/g, '').split('\n');
  const out = [];
  const toc = [];
  const para = [];
  let i = 0;
  const flush = () => {
    if (para.length) out.push(h('p', {}, ...mdInline(para.join(' '))));
    para.length = 0;
  };
  const list = (indent) => {
    const ordered = /\d/.test(MD_LIST.exec(lines[i])[2]);
    const el = h(ordered ? 'ol' : 'ul', {});
    let li = null;
    let text = [];
    const close = () => { if (li) li.prepend(...mdInline(text.join(' '))); };
    while (i < lines.length) {
      const line = lines[i];
      const m = MD_LIST.exec(line);
      const ind = line.match(/^\s*/)[0].length;
      if (m && ind === indent) {
        close();
        li = h('li', {});
        el.append(li);
        text = [m[3]];
        i++;
      } else if (m && ind > indent && li) {
        li.append(list(ind));
      } else if (!m && line.trim() && ind > indent && li) {
        text.push(line.trim());
        i++;
      } else break;
    }
    close();
    return el;
  };
  while (i < lines.length) {
    const l = lines[i];
    let m;
    if (/^```/.test(l)) {
      flush();
      const buf = [];
      i++;
      while (i < lines.length && !/^```/.test(lines[i])) buf.push(lines[i++]);
      i++;
      out.push(h('pre', {}, h('code', {}, buf.join('\n'))));
    } else if ((m = /^(#{1,3}) (.*)$/.exec(l))) {
      flush();
      const id = mdSlug(m[2]);
      out.push(h(`h${m[1].length}`, { id: `manual-${id}` }, ...mdInline(m[2])));
      if (m[1].length === 2) toc.push({ id, text: m[2].replace(/[`*]/g, '') });
      i++;
    } else if (/^\s*\|/.test(l)) {
      flush();
      const rows = [];
      while (i < lines.length && /^\s*\|/.test(lines[i])) rows.push(lines[i++]);
      const cells = (r) => r.trim().replace(/^\|/, '').replace(/\|$/, '').split('|').map((c) => c.trim());
      const body = rows.slice(rows[1] && /^[\s|:-]+$/.test(rows[1]) ? 2 : 1);
      out.push(h('table', { class: 'grid' },
        h('thead', {}, h('tr', {}, ...cells(rows[0]).map((c) => h('th', { scope: 'col' }, ...mdInline(c))))),
        h('tbody', {}, ...body.map((r) => h('tr', {}, ...cells(r).map((c) => h('td', {}, ...mdInline(c))))))));
    } else if (MD_LIST.test(l)) {
      flush();
      out.push(list(l.match(/^\s*/)[0].length));
    } else if (!l.trim()) {
      flush();
      i++;
    } else {
      para.push(l.replace(/^>\s?/, '').trim());
      i++;
    }
  }
  flush();
  return { nodes: out, toc };
}

function manualGo(id) {
  const t = document.getElementById(`manual-${id}`);
  if (t) t.scrollIntoView({ block: 'start' });
}

function renderManual(main) {
  loadManual();
  if (Manual.el && main.firstChild === Manual.el) return;
  if (Manual.text == null) {
    main.replaceChildren(h('section', { class: 'doc' }, h('p', { class: Manual.error ? 'error-text' : 'muted' }, Manual.error || 'Loading the manual…')));
    return;
  }
  const { nodes, toc } = mdRender(Manual.text);
  const doc = h('section', { class: 'doc manual', 'aria-label': 'Manual' }, ...nodes);
  doc.addEventListener('click', (e) => {
    const a = e.target.closest('a');
    if (!a) return;
    const href = a.getAttribute('href') || '';
    e.preventDefault();
    if (href.startsWith('#')) manualGo(href.slice(1));
    else if (/^https?:\/\//.test(href)) openLink(href);
  });
  const nav = h('nav', { class: 'gnav', 'aria-label': 'Manual contents' },
    h('div', { class: 'pane-head' }, h('h1', {}, 'Manual')),
    h('ul', { class: 'mtoc' }, ...toc.map((t) => h('li', {},
      h('a', { href: `#manual-${t.id}`, onclick: (e) => { e.preventDefault(); manualGo(t.id); } }, t.text)))));
  Manual.el = h('div', { class: 'guides manual-view' }, splitter('manualList'), nav, doc);
  main.replaceChildren(Manual.el);
}

// ---------------------------------------------------------------- sounds
// Short tones made with Web Audio (no audio files). Each event has its own
// pattern and its own switch; settings stay on this computer. Sounds only
// accompany what the screen shows, never replace it.
const SOUND_EVENTS = [
  { id: 'direct', label: 'Chat addressed to me', notes: [[660, 90], [990, 140]], on: true },
  { id: 'chat', label: 'Chat to everyone (CQCQCQ)', notes: [[880, 70]], on: false },
  { id: 'message', label: 'Message (ICS-213) received', notes: [[523, 110], [659, 110], [784, 180]], on: true },
  { id: 'file', label: 'File received', notes: [[784, 100], [1047, 160]], on: true },
  { id: 'sent', label: 'Message or file handed off', notes: [[1047, 60], [1047, 60]], on: false },
  { id: 'failed', label: 'Send or transfer failed', notes: [[440, 180], [330, 260]], on: true, wave: 'square' },
  { id: 'linkLost', label: 'Port lost (radio or ratflector)', notes: [[300, 160], [300, 160]], on: true, wave: 'square' },
  { id: 'linkRestored', label: 'Port back up', notes: [[440, 90], [660, 140]], on: true },
  { id: 'position', label: 'Position report received', notes: [[1320, 40]], on: false },
  { id: 'update', label: 'App update available', notes: [[587, 120], [880, 200]], on: true },
];

const Sounds = {
  ctx: null,
  last: {},
  settings: (() => {
    const def = { enabled: true, volume: 0.5, events: Object.fromEntries(SOUND_EVENTS.map((e) => [e.id, e.on])) };
    try {
      const s = JSON.parse(localStorage.getItem('aether.sounds') || 'null');
      return s ? { ...def, ...s, events: { ...def.events, ...(s.events || {}) } } : def;
    } catch {
      return def;
    }
  })(),
  save() {
    try { localStorage.setItem('aether.sounds', JSON.stringify(this.settings)); } catch { /* not persisted */ }
  },
  play(id, force) {
    const ev = SOUND_EVENTS.find((e) => e.id === id);
    if (!ev) return;
    if (!force && (!this.settings.enabled || !this.settings.events[id])) return;
    const now = Date.now();
    if (!force && this.last[id] && now - this.last[id] < 1500) return; // no machine-gunning
    this.last[id] = now;
    try {
      this.ctx = this.ctx || new (window.AudioContext || window.webkitAudioContext)();
      if (this.ctx.state === 'suspended') this.ctx.resume();
      let t = this.ctx.currentTime + 0.02;
      const vol = Math.max(0, Math.min(1, this.settings.volume)) * 0.25;
      for (const [f, ms] of ev.notes) {
        const o = this.ctx.createOscillator();
        const g = this.ctx.createGain();
        o.type = ev.wave || 'sine';
        o.frequency.value = f;
        const d = ms / 1000;
        g.gain.setValueAtTime(0, t);
        g.gain.linearRampToValueAtTime(vol, t + 0.01);
        g.gain.exponentialRampToValueAtTime(0.0001, t + d);
        o.connect(g).connect(this.ctx.destination);
        o.start(t);
        o.stop(t + d + 0.02);
        t += d + 0.04;
      }
    } catch { /* no audio device: stay silent */ }
  },
};

function renderSounds(main) {
  const st = Sounds.settings;
  const vol = h('input', { type: 'range', min: 0, max: 1, step: 0.05, value: st.volume, id: 'snd-vol', 'aria-label': 'Volume' });
  vol.addEventListener('change', () => { st.volume = Number(vol.value); Sounds.save(); Sounds.play('direct', true); });
  main.replaceChildren(h('div', { class: 'doc sounds' },
    h('div', { class: 'doc-head' }, h('h1', {}, 'Sounds')),
    h('p', { class: 'muted' }, 'Short sounds for events, so you notice traffic while looking elsewhere. Each one can be turned on or off; they are saved on this computer.'),
    h('div', { class: 'srow master' },
      h('label', {}, h('input', { type: 'checkbox', checked: st.enabled ? true : null, onchange: (e) => { st.enabled = e.target.checked; Sounds.save(); render(); } }), ' Play sounds'),
      h('label', {}, 'Volume ', vol)),
    h('table', { class: 'grid', 'aria-label': 'Sound for each event' },
      h('thead', {}, h('tr', {}, h('th', { scope: 'col' }, 'On'), h('th', { scope: 'col' }, 'Event'), h('th', { scope: 'col' }, ''))),
      h('tbody', {}, ...SOUND_EVENTS.map((ev) => {
        const id = `snd-${ev.id}`;
        return h('tr', {},
          h('td', {}, h('input', { type: 'checkbox', id, checked: st.events[ev.id] ? true : null, disabled: st.enabled ? null : true, onchange: (e) => { st.events[ev.id] = e.target.checked; Sounds.save(); } })),
          h('td', {}, h('label', { for: id }, ev.label)),
          h('td', {}, h('button', { class: 'btn quiet', type: 'button', onclick: () => Sounds.play(ev.id, true), 'aria-label': `Play the sound for ${ev.label}` }, 'Play')));
      })))));
}

// ---------------------------------------------------------------- routing
function route() {
  const v = (location.hash || '#chat').slice(1);
  S.view = ['chat', 'messages', 'transfers', 'log', 'stations', 'position', 'map', 'station', 'ratflectors', 'radios', 'sounds', 'diagnostics', 'manual'].includes(v) ? v : 'chat';
  if (S.view === 'position') PosForm = null; // fresh from the engine's settings
  if (S.view === 'ratflectors') RflView = null;
  if (S.view === 'log') LogView = null;
  if (S.view === 'station') Prof.el = null; // read the folder and the profile again
  if (S.view !== 'chat') $('#main').replaceChildren();
  if (S.view === 'messages' && S.connected) loadMessages().then(render);
  render();
}
window.addEventListener('hashchange', route);
setInterval(() => { if (S.connected && S.view === 'chat') render(); }, 10000); // refresh "ago"
// Chat shortcuts: Ctrl+L clears the tab, Ctrl+1..9 switch tabs.
document.addEventListener('keydown', (e) => {
  if (e.key === 'Escape') closeMenu();
  if (e.key === 'F1') {
    e.preventDefault();
    location.hash = '#manual';
    return;
  }
  if (S.view !== 'chat' || !S.connected || !(e.ctrlKey || e.metaKey) || e.altKey || e.shiftKey) return;
  if (e.key === 'l' || e.key === 'L') {
    e.preventDefault();
    clearTab();
    return;
  }
  const n = Number(e.key);
  if (Number.isInteger(n) && n >= 1 && n <= 9) {
    const t = chatTabs()[n - 1];
    if (t) {
      e.preventDefault();
      selectTab(t.id);
    }
  }
});

route();
// The connect screen needs the app information (bundled engine or not), so
// fetch it before the first connection attempt.
restoreSplits();
$('#app').append(splitter('rail'));
Shell.init().finally(() => Engine.connect());
