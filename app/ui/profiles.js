// Station: configuration profiles (design note 14 §1). A profile is the
// .toml file the engine starts from; the desktop app reads and writes it
// through its profile_* commands, which keep the file's comments and
// refuse what the engine would refuse. Loaded before app.js, which routes
// at once; it only defines things, and uses app.js's helpers (h, $, S,
// Shell, Engine, render) when called.

/* global h, $, S, Shell, Engine, render, Recent, cleanPath */

// Port kinds the editor offers, with their fields. `k` is the key in the
// file; a dotted key is a key in a sub-table ([port.civ]). `opt`: removed
// from the file when left empty. Later port kinds add themselves here.
const PORT_KINDS = {
  serial: {
    label: 'D-STAR radio',
    blurb: 'An Icom or Kenwood D-STAR radio on a USB or serial port.',
    template: { kind: 'serial', name: 'Radio', path: '', profile: 'icom-ic9700' },
    summary: (p) => `${p.path || '?'} · ${p.profile || ''} · ${p.mode === 'fast' ? 'DV Fast Data' : 'DV slow data'}`,
    fields: [
      { k: 'name', label: 'Name', type: 'text', req: true, hint: 'Shown on the port plate and in chat tabs.' },
      { k: 'path', label: 'Data port', type: 'text', req: true, ph: 'COM5, or /dev/ttyUSB0', hint: 'The radio\'s data port. Radio Setup says which one for your radio.' },
      { k: 'profile', label: 'Radio', type: 'select', req: true, options: [['icom-ic9700', 'Icom IC-9700'], ['icom-id52plus', 'Icom ID-52 PLUS'], ['icom-id52', 'Icom ID-52'], ['icom-ic705', 'Icom IC-705'], ['icom-ic905', 'Icom IC-905'], ['kenwood-tmd750', 'Kenwood TM-D750'], ['kenwood-thd75', 'Kenwood TH-D75']] },
      { k: 'baud', label: 'Speed (baud)', type: 'number', opt: true, ph: '9600' },
      { k: 'mode', label: 'Data mode', type: 'select', opt: true, options: [['slow', 'DV slow data'], ['fast', 'DV Fast Data']] },
      { k: 'link', label: 'Frame format', type: 'select', opt: true, options: [['ecc', 'Error-corrected frames'], ['drats', 'D-RATS compatible mode']] },
      { k: 'chat_sends', label: 'Chat sends', type: 'number', opt: true, ph: '1', hint: 'Most transmissions of a chat line that gets no receipt, 0 to 3.' },
      { k: 'piece_bytes', label: 'Bytes per over', type: 'number', opt: true, ph: 'default', hint: 'Leave empty for the radio\'s default.' },
      { k: 'flow', label: 'Flow control', type: 'select', opt: true, options: [['xonxoff', 'XON/XOFF (default)'], ['none', 'None'], ['software', 'Driver XON/XOFF (old)']] },
      { k: 'civ.path', label: 'CI-V port', type: 'text', opt: true, ph: 'COM6', hint: 'Optional: the radio\'s control port, for repeater checks and the Fast Data setting.' },
      { k: 'civ.addr', label: 'CI-V address', type: 'text', opt: true, ph: 'A2' },
      { k: 'route.via', label: 'Route', type: 'select', opt: true, options: [['direct', 'Simplex'], ['repeater', 'Through a repeater']] },
      { k: 'route.repeater', label: 'Repeater', type: 'text', opt: true, ph: 'W4DOC C' },
      { k: 'route.scope', label: 'Reaches', type: 'select', opt: true, options: [['repeater', 'The repeater only'], ['reflector', 'Its linked reflector']] },
    ],
  },
  packet: {
    label: 'Packet modem',
    blurb: 'An FM radio through a sound modem or TNC: Direwolf, UZ7HO Soundmodem, or a radio with a built-in TNC. Traffic goes as AX.25 UI frames, which D-RATS stations on packet read.',
    template: { kind: 'packet', name: 'FM', protocol: 'kiss', host: '127.0.0.1', tcp_port: 8001 },
    summary: (p) => `${(p.protocol || 'kiss').toUpperCase()} on ${p.serial || `${p.host || '127.0.0.1'}:${p.tcp_port || (p.protocol === 'agwpe' ? 8000 : 8001)}`}${p.repeater ? ' · repeater' : ''}`,
    fields: [
      { k: 'name', label: 'Name', type: 'text', req: true },
      { k: 'protocol', label: 'Protocol', type: 'select', opt: true, options: [['kiss', 'KISS'], ['agwpe', 'AGWPE']], hint: 'Direwolf: KISS on port 8001, or AGWPE on 8000. Soundmodem: AGWPE on 8000, or KISS on 8100.' },
      { k: 'host', label: 'Modem address', type: 'text', opt: true, ph: '127.0.0.1', hint: 'Leave empty for a TNC on a serial port.' },
      { k: 'tcp_port', label: 'Modem port', type: 'number', opt: true, ph: '8001' },
      { k: 'serial', label: 'Serial port', type: 'text', opt: true, ph: 'COM7', hint: 'KISS over a serial port instead of the network: a radio\'s TNC or a hardware TNC. Leave Modem address empty.' },
      { k: 'baud', label: 'Serial speed (baud)', type: 'number', opt: true, ph: '9600' },
      { k: 'agw_port', label: 'AGWPE radio port', type: 'number', opt: true, ph: '0', hint: 'AGWPE only: 0 for the first radio.' },
      { k: 'modem', label: 'Modem speed', type: 'select', opt: true, options: [['afsk1200', '1200 baud AFSK'], ['g3ruh9600', '9600 baud G3RUH']] },
      { k: 'link', label: 'Frame format', type: 'select', opt: true, options: [['ecc', 'Error-corrected frames'], ['drats', 'D-RATS compatible mode']] },
      { k: 'txdelay_ms', label: 'TX delay (ms)', type: 'number', opt: true, ph: 'the modem\'s own', hint: 'KISS only. Leave empty to keep the modem\'s setting.' },
      { k: 'repeater', label: 'Through an FM repeater', type: 'bool' },
    ],
  },
  rpmi: {
    label: 'HF or FM modem',
    blurb: 'A data modem that connects to one station at a time: Aether HF, VARA HF, VARA FM, Mercury or Data2G, through RadioPost\'s modem interface (RPMI). The other station runs Aether DV too.',
    template: { kind: 'rpmi', name: 'HF', modem: 'aether' },
    summary: (p) => `${({ aether: 'Aether HF', 'vara-hf': 'VARA HF', 'vara-fm': 'VARA FM', mercury: 'Mercury', data2g: 'Data2G', adapter: 'RPMI adapter' })[p.modem] || p.modem} at ${p.address || (p.modem === 'adapter' ? '127.0.0.1:8600' : '127.0.0.1:8300')}`,
    fields: [
      { k: 'name', label: 'Name', type: 'text', req: true },
      { k: 'modem', label: 'Modem', type: 'select', req: true, options: [['aether', 'Aether HF (its VARA-compatible port)'], ['vara-hf', 'VARA HF'], ['vara-fm', 'VARA FM'], ['mercury', 'Mercury'], ['data2g', 'Data2G'], ['adapter', 'An RPMI adapter already running']] },
      { k: 'address', label: 'Modem address', type: 'text', opt: true, ph: '127.0.0.1:8300', hint: 'The modem\'s command port: 127.0.0.1:8300 unless you changed it. For an RPMI adapter, its port, 127.0.0.1:8600 by default.' },
      { k: 'bandwidth', label: 'Bandwidth (Hz)', type: 'number', opt: true, ph: 'the modem\'s own', hint: 'VARA HF and Aether HF: 500, 2300 or 2750.' },
      { k: 'idle_s', label: 'Hang up after (s)', type: 'number', opt: true, ph: '60', hint: '10 to 3600 seconds with nothing to send or receive.' },
      { k: 'listen', label: 'Answer calls', type: 'bool', on: true },
    ],
  },
  text: {
    label: 'MT63 text',
    blurb: 'Chat lines and ICS-213 messages as text in MT63, the way ARES groups use flmsg. Stations running flmsg read Aether DV\'s messages and the reverse. Nothing is acknowledged: a message sent this way ends Unconfirmed.',
    template: { kind: 'text', name: 'MT63', modem: 'fldigi', mode: 'MT63-2KL' },
    summary: (p) => `${p.modem === 'rpmi' ? 'RPMI broadcasts' : 'fldigi'} at ${p.address || (p.modem === 'rpmi' ? '127.0.0.1:8600' : '127.0.0.1:7362')} · ${p.mode || 'MT63-2KL'}`,
    fields: [
      { k: 'name', label: 'Name', type: 'text', req: true },
      { k: 'modem', label: 'Modem', type: 'select', opt: true, options: [['fldigi', 'fldigi'], ['rpmi', 'An RPMI modem that carries broadcasts']] },
      { k: 'address', label: 'Modem address', type: 'text', opt: true, ph: '127.0.0.1:7362', hint: 'fldigi\'s XML-RPC port, 127.0.0.1:7362 unless changed. For an RPMI modem, its adapter, 127.0.0.1:8600.' },
      { k: 'mode', label: 'Mode', type: 'select', opt: true, options: [['MT63-2KL', 'MT63-2000 long (MT63-2KL)'], ['MT63-1KS', 'MT63-1000 short (MT63-1KS)'], ['MT63-2KS', 'MT63-2000 short'], ['MT63-1KL', 'MT63-1000 long'], ['MT63-500S', 'MT63-500 short'], ['MT63-500L', 'MT63-500 long']] },
    ],
  },
  ratflector: {
    label: 'Ratflector',
    blurb: 'A D-RATS server on the internet. Every station connected to it hears every other.',
    template: { kind: 'ratflector', name: 'net', host: '', tcp_port: 9000 },
    summary: (p) => `${p.host || '?'}:${p.tcp_port || 9000}${p.disabled ? ' · Disabled' : ''}`,
    fields: [
      { k: 'name', label: 'Name', type: 'text', req: true },
      { k: 'host', label: 'Host', type: 'text', req: true, ph: 'ratflector.example.org' },
      { k: 'tcp_port', label: 'Port', type: 'number', opt: true, ph: '9000' },
      { k: 'password', label: 'Password', type: 'password', opt: true },
      { k: 'disabled', label: 'Disabled', type: 'bool' },
    ],
  },
};

const STATION_FIELDS = [
  { k: 'callsign', label: 'Call sign', type: 'text', req: true, hint: 'With an SSID if this computer runs a second station, such as KK4ODA-1.' },
  { k: 'db', label: 'Database file', type: 'text', opt: true, ph: 'aether.db', hint: 'Messages, chat and transfers. A file name alone is put beside the profile.' },
  { k: 'files_dir', label: 'Received files folder', type: 'text', opt: true, ph: 'Documents/Aether DV/Received/CALL' },
  { k: 'receipt_wait_s', label: 'Receipt wait (s)', type: 'number', opt: true, ph: '45', hint: '5 to 600. How long to wait for another station\'s chat receipt.' },
  { k: 'max_incoming_kib', label: 'Largest incoming file (KiB)', type: 'number', opt: true, ph: '4096' },
  { k: 'capture', label: 'Record captures at start', type: 'bool' },
  { k: 'capture_dir', label: 'Captures folder', type: 'text', opt: true },
  { k: 'api_listen', label: 'Engine address', type: 'text', opt: true, ph: '127.0.0.1:7373' },
];

const Prof = {
  dir: '',        // folder shown in the list
  list: null,     // profiles in it, or null before the first read
  cur: null,      // {path, name, config, problem} being edited
  editing: null,  // index of the port whose form is open
  msg: '', err: '',
  busy: false,
  el: null,
  opened: null,   // path the editor opened last (to follow the running engine)
};

function profTauri() {
  return window.__TAURI__ && window.__TAURI__.core;
}

function getKey(obj, k) {
  return k.split('.').reduce((o, part) => (o == null ? undefined : o[part]), obj);
}

// Set a dotted key; an empty optional value removes it, and an emptied
// sub-table goes too.
function setKey(obj, k, v) {
  const parts = k.split('.');
  let o = obj;
  for (const part of parts.slice(0, -1)) {
    if (o[part] == null || typeof o[part] !== 'object') o[part] = {};
    o = o[part];
  }
  const last = parts[parts.length - 1];
  if (v === undefined) delete o[last];
  else o[last] = v;
  if (parts.length > 1 && Object.keys(o).length === 0) delete obj[parts[0]];
}

// One field's control; `onchange` gets the typed value (undefined = remove).
function profField(f, value, onchange) {
  const id = `pf-${f.k.replace(/\W/g, '-')}`;
  let ctl;
  const read = () => {
    // A checkbox on by default (`on`) writes only `false`; others only `true`.
    if (f.type === 'bool') return f.on ? (ctl.checked ? undefined : false) : (ctl.checked ? true : undefined);
    const raw = ctl.value.trim();
    if (raw === '') return f.opt || f.type === 'select' ? undefined : '';
    if (f.type === 'number') return Number.isFinite(Number(raw)) ? Number(raw) : raw;
    return raw;
  };
  if (f.type === 'select') {
    const opts = f.options.slice();
    if (value != null && !opts.some(([v]) => v === String(value))) opts.push([String(value), String(value)]);
    ctl = h('select', { class: 'field', id },
      f.opt ? h('option', { value: '' }, 'Default') : null,
      ...opts.map(([v, l]) => h('option', { value: v, selected: String(value) === v }, l)));
  } else if (f.type === 'bool') {
    ctl = h('input', { type: 'checkbox', id, checked: f.on ? value !== false : !!value });
  } else {
    ctl = h('input', {
      class: 'field', id, type: f.type === 'password' ? 'password' : f.type === 'number' ? 'number' : 'text',
      value: value == null ? '' : String(value), placeholder: f.ph || null, required: f.req || null, autocomplete: 'off',
    });
  }
  ctl.addEventListener('change', () => onchange(read()));
  return h('div', { class: 'prow' }, h('label', { for: id }, f.label),
    h('div', { class: 'pctl' }, ctl, f.hint ? h('p', { class: 'hint faint' }, f.hint) : null));
}

async function profLoadList() {
  const t = profTauri();
  if (!t) return;
  try {
    if (!Prof.dir) Prof.dir = localStorage.getItem('aether.profileDir') || await t.invoke('profiles_dir');
    const r = await t.invoke('profiles_list', { dir: Prof.dir });
    Prof.dir = r.dir;
    Prof.list = r.profiles;
  } catch (e) {
    Prof.list = [];
    Prof.err = String(e);
  }
  profDraw();
}

async function profOpen(path) {
  const t = profTauri();
  Prof.err = Prof.msg = '';
  try {
    Prof.cur = await t.invoke('profile_read', { path });
    Prof.opened = path;
    Prof.editing = null;
  } catch (e) {
    Prof.err = String(e);
  }
  profDraw();
}

// The engine running now started from this profile (and this app started it).
function profIsRunning(path) {
  return S.connected && S.profilePath && path && S.profilePath === path;
}

async function profSave(restart) {
  const t = profTauri();
  Prof.err = Prof.msg = '';
  Prof.busy = true;
  profDraw();
  try {
    Prof.cur = await t.invoke('profile_write', { path: Prof.cur.path, config: Prof.cur.config });
    Prof.msg = 'Saved.';
    if (restart) await profRestart(Prof.cur.path);
  } catch (e) {
    Prof.err = String(e);
  }
  Prof.busy = false;
  profDraw();
}

// Start the engine from `path`, stopping the one this app started first.
async function profRestart(path) {
  const t = profTauri();
  if (Shell.info && Shell.info.engineStartedHere) {
    await t.invoke('engine_stop');
    Shell.info.engineStartedHere = false;
    S.connected = false;
  }
  let api = '';
  try { api = localStorage.getItem('aether.api') || ''; } catch { /* blocked */ }
  await t.invoke('engine_start', { config: path, api: api.trim() || null });
  Recent.add(path);
  try { localStorage.setItem('aether.config', path); } catch { /* blocked */ }
  if (Shell.info) Shell.info.engineStartedHere = true;
  Prof.msg = 'The engine started with this profile.';
  Engine.retry = 1000;
  if (Engine.ws) Engine.ws.close();
  else Engine.connect();
}

async function profAction(kind, p) {
  const t = profTauri();
  Prof.err = Prof.msg = '';
  try {
    if (kind === 'start') {
      await profRestart(p.path);
    } else if (kind === 'duplicate' || kind === 'rename') {
      const name = window.prompt(kind === 'rename' ? `New name for ${p.name}:` : `Name of the copy of ${p.name}:`, kind === 'rename' ? p.name : `${p.name} copy`);
      if (!name) return;
      if (kind === 'rename' && profIsRunning(p.path)) throw new Error('The engine is running from this profile. Stop it first (Diagnostics, About), then rename the profile.');
      const to = await t.invoke(kind === 'rename' ? 'profile_rename' : 'profile_duplicate', { path: p.path, name });
      Prof.msg = kind === 'rename' ? `Renamed to ${name}.` : `Copied to ${name}.`;
      if (Prof.cur && Prof.cur.path === p.path && kind === 'rename') Prof.cur.path = to;
    }
  } catch (e) {
    Prof.err = String(e.message || e);
  }
  await profLoadList();
}

async function profNew(form) {
  const t = profTauri();
  const fd = new FormData(form);
  Prof.err = Prof.msg = '';
  try {
    const p = await t.invoke('profile_create', {
      dir: Prof.dir, name: String(fd.get('name') || ''),
      config: { callsign: String(fd.get('callsign') || '').trim().toUpperCase(), db: `${String(fd.get('name') || 'station').trim()}.db` },
    });
    Prof.cur = p;
    Prof.opened = p.path;
    Prof.editing = null;
    Prof.msg = 'Profile made. Add its first port below, then save.';
    await profLoadList();
  } catch (e) {
    Prof.err = String(e);
    profDraw();
  }
}

function renderStation(main) {
  if (!profTauri()) {
    main.replaceChildren(h('div', { class: 'doc posview' },
      h('div', { class: 'doc-head' }, h('h1', {}, 'Station')),
      h('p', {}, 'Profiles are edited in the desktop app.'),
      S.profilePath ? h('p', { class: 'muted' }, `This engine started from ${S.profilePath}.`) : null));
    return;
  }
  if (Prof.el && main.contains(Prof.el)) {
    profDraw();
    return;
  }
  Prof.el = h('div', { class: 'doc posview profview' });
  main.replaceChildren(Prof.el);
  main.scrollTop = 0;
  // Follow the running engine's profile when Station opens.
  if (S.connected && S.profilePath && Prof.opened !== S.profilePath) {
    profOpen(S.profilePath);
  } else if (Prof.cur) {
    profOpen(Prof.cur.path);
  }
  profLoadList();
  profDraw();
}

function profDraw() {
  if (!Prof.el) return;
  const kids = [h('div', { class: 'doc-head' }, h('h1', {}, 'Station'))];
  kids.push(h('p', { class: 'lede' }, 'A profile holds a station: its call sign, its ports, and where it keeps its files. It is a .toml file, the configuration file the engine starts from, and the app keeps any comments written in it.'));
  if (Prof.err) kids.push(h('p', { class: 'error-text', role: 'alert' }, Prof.err));
  if (Prof.msg) kids.push(h('p', { class: 'ok-text', role: 'status' }, Prof.msg));
  kids.push(Prof.cur ? profEditor() : profListView());
  Prof.el.replaceChildren(...kids);
}

function profListView() {
  const bundled = !!(Shell.info && Shell.info.bundledEngine);
  const folder = h('input', { class: 'field', id: 'pf-dir', value: Prof.dir || '' });
  const rows = (Prof.list || []).map((p) => h('tr', {},
    h('td', {}, h('b', {}, p.name), profIsRunning(p.path) ? h('span', { class: 'faint' }, ' (running)') : null),
    h('td', { class: 'call' }, p.callsign || ''),
    h('td', {}, p.problem ? h('span', { class: 'error-text' }, p.problem) : `${p.ports} ${p.ports === 1 ? 'port' : 'ports'}`),
    h('td', { class: 'actions' },
      h('button', { class: 'btn', type: 'button', onclick: () => profOpen(p.path) }, 'Edit'), ' ',
      bundled && !profIsRunning(p.path) && !p.problem ? h('button', { class: 'btn', type: 'button', onclick: () => profAction('start', p) }, 'Start') : null, ' ',
      h('button', { class: 'btn quiet', type: 'button', onclick: () => profAction('duplicate', p) }, 'Duplicate'), ' ',
      h('button', { class: 'btn quiet', type: 'button', onclick: () => profAction('rename', p) }, 'Rename'))));
  const newForm = h('form', {
    class: 'posform', 'aria-label': 'New profile',
    onsubmit: (e) => { e.preventDefault(); profNew(newForm); },
  }, h('fieldset', {}, h('legend', {}, 'New profile'),
    h('div', { class: 'prow' }, h('label', { for: 'pf-new-name' }, 'Profile name'), h('div', { class: 'pctl' }, h('input', { class: 'field', id: 'pf-new-name', name: 'name', required: true, placeholder: 'Home station' }))),
    h('div', { class: 'prow' }, h('label', { for: 'pf-new-call' }, 'Call sign'), h('div', { class: 'pctl' }, h('input', { class: 'field', id: 'pf-new-call', name: 'callsign', required: true, autocomplete: 'off' }))),
    h('div', { class: 'pos-actions' }, h('button', { class: 'btn primary', type: 'submit' }, 'New profile'))));
  return h('div', {},
    h('div', { class: 'prow' }, h('label', { for: 'pf-dir' }, 'Folder'),
      h('div', { class: 'pctl inline' }, folder,
        h('button', { class: 'btn', type: 'button', onclick: () => {
          Prof.dir = cleanPath(folder.value);
          try { localStorage.setItem('aether.profileDir', Prof.dir); } catch { /* blocked */ }
          profLoadList();
        } }, 'Show profiles'),
        window.__TAURI__ ? h('button', { class: 'btn quiet', type: 'button', onclick: () => window.__TAURI__.core.invoke('open_folder', { path: Prof.dir }).catch((e) => { Prof.err = String(e); profDraw(); }) }, 'Show in folder') : null)),
    Prof.list === null ? h('p', { class: 'faint' }, 'Reading the folder…')
      : rows.length ? h('table', { class: 'grid' }, h('thead', {}, h('tr', {}, ...['Profile', 'Call sign', 'Ports', ''].map((c) => h('th', { scope: 'col' }, c)))), h('tbody', {}, ...rows))
        : h('p', { class: 'faint' }, 'No profiles in this folder yet.'),
    newForm);
}

function profEditor() {
  const p = Prof.cur;
  const c = p.config;
  if (!Array.isArray(c.port)) c.port = [];
  const running = profIsRunning(p.path);
  const canRestart = running && Shell.info && Shell.info.engineStartedHere;
  const bundled = !!(Shell.info && Shell.info.bundledEngine);
  const station = h('fieldset', {}, h('legend', {}, 'Station'),
    ...STATION_FIELDS.map((f) => profField(f, getKey(c, f.k), (v) => { setKey(c, f.k, v); })));
  const ports = h('fieldset', {}, h('legend', {}, 'Ports'),
    c.port.length ? h('table', { class: 'grid' },
      h('thead', {}, h('tr', {}, ...['Name', 'Kind', 'Settings', ''].map((x) => h('th', { scope: 'col' }, x)))),
      h('tbody', {}, ...c.port.map((port, i) => {
        const kind = PORT_KINDS[port.kind];
        return h('tr', {},
          h('td', {}, port.name || '?'),
          h('td', {}, kind ? kind.label : port.kind),
          h('td', { class: 'faint' }, kind ? kind.summary(port) : ''),
          h('td', { class: 'actions' },
            kind ? h('button', { class: 'btn', type: 'button', 'aria-label': `Edit ${port.name}`, onclick: () => { Prof.editing = i; profDraw(); } }, 'Edit') : null, ' ',
            h('button', { class: 'btn quiet', type: 'button', 'aria-label': `Move ${port.name} up`, disabled: i === 0, onclick: () => { c.port.splice(i - 1, 0, c.port.splice(i, 1)[0]); Prof.editing = null; profDraw(); } }, 'Up'), ' ',
            h('button', { class: 'btn quiet', type: 'button', 'aria-label': `Remove ${port.name}`, onclick: () => { if (window.confirm(`Remove the port ${port.name} from this profile? It is gone once you save.`)) { c.port.splice(i, 1); Prof.editing = null; profDraw(); } } }, 'Remove')));
      }))) : h('p', { class: 'faint' }, 'No ports yet. A station needs at least one: a radio, a ratflector, or a modem.'),
    Prof.editing != null && c.port[Prof.editing] ? profPortForm(c.port[Prof.editing]) : null,
    profAddPort(c));
  return h('form', { class: 'posform', 'aria-label': `Profile ${p.name}`, onsubmit: (e) => { e.preventDefault(); profSave(false); } },
    h('p', { class: 'muted' }, h('b', {}, p.name), ` · ${p.path}`, running ? ' · the engine is running from this profile' : ''),
    p.problem ? h('p', { class: 'error-text' }, `The engine would refuse this profile as saved: ${p.problem}`) : null,
    station, ports,
    h('fieldset', {}, h('legend', {}, 'Position and GPS'),
      h('p', { class: 'hint faint' }, 'They are set under My position. What the profile says about them is kept as written.')),
    h('div', { class: 'pos-actions' },
      h('button', { class: 'btn primary', type: 'submit', disabled: Prof.busy }, 'Save'),
      canRestart ? h('button', { class: 'btn', type: 'button', disabled: Prof.busy, onclick: () => profSave(true) }, 'Save and restart') : null,
      !S.connected && bundled ? h('button', { class: 'btn', type: 'button', disabled: Prof.busy, onclick: () => profSave(true) }, 'Save and start') : null,
      h('button', { class: 'btn quiet', type: 'button', onclick: () => { Prof.cur = null; Prof.editing = null; Prof.msg = Prof.err = ''; profLoadList(); } }, 'Close'),
      running ? h('p', { class: 'hint faint' }, 'Changes to the station and its ports take effect when the engine restarts. Ratflectors added, changed or disabled under Ratflectors are saved to this profile at once; close and open it again to see them here.') : null));
}

function profPortForm(port) {
  const kind = PORT_KINDS[port.kind];
  return h('div', { class: 'portform' },
    h('h3', {}, `${kind.label}: ${port.name || ''}`),
    h('p', { class: 'hint faint' }, kind.blurb),
    ...kind.fields.map((f) => profField(f, getKey(port, f.k), (v) => { setKey(port, f.k, v); })),
    h('div', { class: 'pos-actions' }, h('button', { class: 'btn', type: 'button', onclick: () => { Prof.editing = null; profDraw(); } }, 'Done')));
}

function profAddPort(c) {
  const sel = h('select', { class: 'field', id: 'pf-add-kind', 'aria-label': 'Kind of port' },
    ...Object.entries(PORT_KINDS).map(([k, v]) => h('option', { value: k }, v.label)));
  return h('div', { class: 'pos-actions' }, sel,
    h('button', { class: 'btn', type: 'button', onclick: () => {
      const kind = PORT_KINDS[sel.value];
      const port = JSON.parse(JSON.stringify(kind.template));
      let n = 1;
      const base = port.name;
      while (c.port.some((x) => x.name === port.name)) port.name = `${base} ${++n}`;
      c.port.push(port);
      Prof.editing = c.port.length - 1;
      profDraw();
    } }, 'Add port'));
}
