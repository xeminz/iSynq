// iSynq – iPhone-Web-App (ES-Modul, ohne Bibliotheken).
//
// Läuft über http://<LAN-IP>:47474 und ist damit KEIN Secure Context:
// kein navigator.clipboard, navigator.share, Service Worker, Notification,
// crypto.randomUUID oder getUserMedia. Fremddaten nur per textContent.
// Anmeldung per HttpOnly-Cookie (setzt der Server bei POST /api/pair).

const CODE_ALPHABET = 'ABCDEFGHJKLMNPQRSTUVWXYZ23456789';
const CODE_LENGTH = 8;
const NAME_MAX = 64;
const MAX_TEXT_BYTES = 1024 * 1024; // 1 MiB, wie der Server
const MAX_FILE_BYTES = 2 * 1024 * 1024 * 1024; // 2 GiB, wie der Server
const API_TIMEOUT_MS = 15000;
const POLL_MS = 10000;
const NET_ERROR_TEXT = 'PC nicht erreichbar – ist iSynq am PC gestartet und bist du im selben WLAN?';
const REPAIR_TEXT = 'Bitte neu koppeln. Scanne den QR-Code am PC oder gib den Code ein.';

const STORE_NAME = 'isynq.deviceName';
const STORE_PAIRED = 'isynq.paired';
const STORE_A2HS_HIDDEN = 'isynq.a2hsHidden';

// ---------------------------------------------------------------------------
// Hilfen
// ---------------------------------------------------------------------------

const $ = (id) => {
  const el = document.getElementById(id);
  if (!el) throw new Error('Element fehlt: ' + id);
  return el;
};

const el = {
  netError: $('net-error'),
  netErrorText: $('net-error-text'),
  netErrorRetry: $('net-error-retry'),
  toast: $('toast'),

  screens: {
    loading: $('screen-loading'),
    pair: $('screen-pair'),
    paired: $('screen-paired'),
    main: $('screen-main'),
  },
  loadingText: document.querySelector('#screen-loading p'),
  loadingSpinner: document.querySelector('#screen-loading .spinner'),

  pairNotice: $('pair-notice'),
  pairForm: $('pair-form'),
  pairCode: $('pair-code'),
  pairName: $('pair-name'),
  pairError: $('pair-error'),
  pairSubmit: $('pair-submit'),

  pairedPc: $('paired-pc'),
  pairedA2hs: $('paired-a2hs'),
  pairedContinue: $('paired-continue'),

  mainPc: $('main-pc'),
  openSettings: $('open-settings'),
  a2hsHint: $('a2hs-hint'),
  a2hsDismiss: $('a2hs-dismiss'),

  textInput: $('text-input'),
  sendText: $('send-text'),
  textStatus: $('text-status'),

  fileInput: $('file-input'),
  fileLabel: $('file-label'),
  uploadPanel: $('upload-panel'),
  uploadOverall: $('upload-overall'),
  uploadRetry: $('upload-retry'),
  uploadList: $('upload-list'),
  uploadNote: $('upload-note'),

  outboxList: $('outbox-list'),
  outboxEmpty: $('outbox-empty'),
  outboxTitle: $('outbox-title'),
  historyList: $('history-list'),
  historyEmpty: $('history-empty'),
  clearHistory: $('clear-history'),

  settings: $('settings'),
  settingsBackdrop: $('settings-backdrop'),
  closeSettings: $('close-settings'),
  settingsDevice: $('settings-device'),
  settingsPc: $('settings-pc'),
  shortcutCreate: $('shortcut-create'),
  shortcutError: $('shortcut-error'),
  shortcutResult: $('shortcut-result'),
  shortcutUrl: $('shortcut-url'),
  shortcutToken: $('shortcut-token'),
  copyShortcutUrl: $('copy-shortcut-url'),
  copyShortcutToken: $('copy-shortcut-token'),
  repair: $('repair'),
};

const state = {
  screen: 'loading',
  session: null, // { deviceId, deviceName, kind, pcName }
  history: [],
  historySig: null, // null = Liste noch nie gezeichnet
  historyLoading: false,
  historyAgain: false,
  expanded: new Set(),
  outboxSig: null,
  outboxLoading: false,
  pollTimer: 0,
  textBusy: false,
  textStatusTimer: 0,
  uploads: [], // { id, file, status, loaded, error, refs }
  uploading: false,
  shortcut: null, // { url, token }
  netRetry: null,
  toastTimer: 0,
};

class NetworkError extends Error {}
class AuthError extends Error {}
class ApiError extends Error {
  constructor(status, code, message) {
    super(message);
    this.status = status;
    this.code = code;
  }
}

/** Nur Strings durchlassen, alles andere wird ''. */
function str(v) {
  return typeof v === 'string' ? v : '';
}

function storeGet(key) {
  try {
    return window.localStorage.getItem(key);
  } catch {
    return null;
  }
}

function storeSet(key, value) {
  try {
    window.localStorage.setItem(key, value);
  } catch {
    /* privater Modus o. Ä. – egal */
  }
}

/** Zufällige ID (crypto.getRandomValues geht auch ohne Secure Context). */
function randomId() {
  const bytes = new Uint8Array(16);
  crypto.getRandomValues(bytes);
  let out = '';
  for (const b of bytes) out += b.toString(16).padStart(2, '0');
  return out;
}

function isStandalone() {
  if (window.navigator.standalone === true) return true;
  try {
    return window.matchMedia('(display-mode: standalone)').matches;
  } catch {
    return false;
  }
}

function utf8Length(s) {
  return new TextEncoder().encode(s).length;
}

const sizeFormat = new Intl.NumberFormat('de-DE', { maximumFractionDigits: 1 });

function formatSize(bytes) {
  const n = Number(bytes);
  if (!Number.isFinite(n) || n < 0) return '';
  if (n < 1000) return `${n} B`;
  if (n < 1000 * 1000) return `${sizeFormat.format(n / 1000)} KB`;
  if (n < 1000 * 1000 * 1000) return `${sizeFormat.format(n / (1000 * 1000))} MB`;
  return `${sizeFormat.format(n / (1000 * 1000 * 1000))} GB`;
}

function relativeTime(iso) {
  const t = Date.parse(str(iso));
  if (!Number.isFinite(t)) return '';
  const sec = Math.max(0, Math.round((Date.now() - t) / 1000));
  if (sec < 45) return 'gerade eben';
  const min = Math.max(1, Math.round(sec / 60));
  if (min < 60) return `vor ${min} Min.`;
  const hours = Math.floor(min / 60);
  if (hours < 24) return `vor ${hours} Std.`;
  const days = Math.floor(hours / 24);
  if (days === 1) return 'gestern';
  if (days < 7) return `vor ${days} Tagen`;
  return new Date(t).toLocaleDateString('de-DE', { day: 'numeric', month: 'short', year: 'numeric' });
}

function absoluteTime(iso) {
  const t = Date.parse(str(iso));
  if (!Number.isFinite(t)) return '';
  return new Date(t).toLocaleString('de-DE', { dateStyle: 'medium', timeStyle: 'short' });
}

/** Gibt die URL nur zurück, wenn sie http: oder https: ist. */
function safeHttpUrl(value) {
  const s = str(value);
  if (!s) return null;
  try {
    const u = new URL(s);
    return u.protocol === 'http:' || u.protocol === 'https:' ? u.href : null;
  } catch {
    return null;
  }
}

function normalizeCode(raw) {
  return str(raw)
    .toUpperCase()
    .replace(/[\s\-‐-―−]/g, '');
}

function isValidCode(code) {
  if (code.length !== CODE_LENGTH) return false;
  for (const ch of code) if (!CODE_ALPHABET.includes(ch)) return false;
  return true;
}

function normalizeName(raw) {
  const name = str(raw).replace(/\s+/g, ' ').trim();
  return Array.from(name).slice(0, NAME_MAX).join('') || 'iPhone';
}

function savedName() {
  return normalizeName(storeGet(STORE_NAME) || 'iPhone');
}

// ---------------------------------------------------------------------------
// Kopieren (synchron im Klick-Handler, ohne navigator.clipboard)
// ---------------------------------------------------------------------------

/**
 * Kopiert Text über ein unsichtbares <textarea readonly> und execCommand('copy').
 * MUSS synchron im Klick-Handler laufen (vorher kein await), sonst blockt iOS.
 */
function copyText(value) {
  const text = str(value);
  if (!text) return false;
  const prevFocus = document.activeElement;
  const ta = document.createElement('textarea');
  ta.className = 'copy-helper';
  ta.value = text;
  ta.setAttribute('readonly', '');
  ta.setAttribute('aria-hidden', 'true');
  ta.tabIndex = -1;
  document.body.appendChild(ta);
  let ok = false;
  try {
    ta.select();
    ta.setSelectionRange(0, text.length);
    ok = document.execCommand('copy');
  } catch {
    ok = false;
  } finally {
    ta.remove();
    const sel = window.getSelection ? window.getSelection() : null;
    if (sel) sel.removeAllRanges();
    if (prevFocus instanceof HTMLButtonElement) prevFocus.focus({ preventScroll: true });
  }
  return ok;
}

/** Kopieren mit kurzer Rückmeldung am Button. */
function copyWithFeedback(button, value) {
  const ok = copyText(value);
  if (ok) {
    const original = button.dataset.label || button.textContent;
    button.dataset.label = original;
    button.textContent = 'Kopiert ✓';
    button.classList.add('is-done');
    window.setTimeout(() => {
      button.textContent = button.dataset.label || 'Kopieren';
      button.classList.remove('is-done');
    }, 1500);
  } else {
    showToast('Kopieren ging nicht. Halte den Text gedrückt und wähle „Kopieren“.', 3500);
  }
  return ok;
}

// ---------------------------------------------------------------------------
// Netzwerk
// ---------------------------------------------------------------------------

function defaultErrorMessage(status, code) {
  if (status === 429) return 'Zu viele Versuche. Warte kurz und versuch es dann nochmal.';
  if (status === 413) return 'Zu groß für den PC.';
  if (code === 'empty') return 'Der Text ist leer.';
  if (status === 403 || status === 421) return 'Der PC hat die Anfrage abgelehnt.';
  if (status >= 500) return 'Auf dem PC ist ein Fehler passiert. Versuch es nochmal.';
  return 'Das hat nicht geklappt. Versuch es nochmal.';
}

function apiErrorFrom(status, data) {
  const code = data ? str(data.error) : '';
  const message = data ? str(data.message).trim() : '';
  return new ApiError(status, code, message || defaultErrorMessage(status, code));
}

/**
 * JSON-Aufruf an die eigene API (gleicher Origin, Cookie geht automatisch mit).
 * auth=true: 401 führt zum Kopplungsbildschirm („Bitte neu koppeln“).
 * owner: die aufrufende Funktion. Ein Erfolg blendet den Netzwerk-Hinweis nur aus,
 * wenn er zu genau dieser Funktion gehört (ein Verlaufs-Abruf im Hintergrund soll
 * den Hinweis eines fehlgeschlagenen Sendens nicht verstecken).
 */
async function api(method, path, body, { auth = true, owner = null } = {}) {
  const ctrl = typeof AbortController === 'function' ? new AbortController() : null;
  const timer = ctrl ? window.setTimeout(() => ctrl.abort(), API_TIMEOUT_MS) : 0;
  const init = {
    method,
    credentials: 'same-origin',
    cache: 'no-store',
    headers: { Accept: 'application/json' },
  };
  if (ctrl) init.signal = ctrl.signal;
  if (body !== undefined) {
    init.headers['Content-Type'] = 'application/json';
    init.body = JSON.stringify(body);
  }

  let res;
  let data = null;
  try {
    res = await fetch(path, init);
    const text = await res.text();
    if (text) {
      try {
        data = JSON.parse(text);
      } catch {
        data = null;
      }
    }
  } catch {
    throw new NetworkError(NET_ERROR_TEXT);
  } finally {
    window.clearTimeout(timer);
  }

  if (res.status === 401 && auth) {
    onUnauthorized();
    throw new AuthError('unauthorized');
  }
  if (!res.ok) throw apiErrorFrom(res.status, data);
  if (owner && state.netRetry === owner) hideNetError();
  return data && typeof data === 'object' ? data : {};
}

function showNetError(retry, text = NET_ERROR_TEXT) {
  state.netRetry = typeof retry === 'function' ? retry : null;
  el.netErrorText.textContent = text;
  el.netErrorRetry.hidden = !state.netRetry;
  el.netError.hidden = false;
}

function hideNetError() {
  el.netError.hidden = true;
  state.netRetry = null;
}

function onUnauthorized() {
  stopPolling();
  state.session = null;
  closeSettings();
  const remembered = storeGet(STORE_PAIRED) === '1';
  showPair(remembered ? REPAIR_TEXT : '');
}

// ---------------------------------------------------------------------------
// Bildschirme
// ---------------------------------------------------------------------------

function showScreen(name) {
  for (const [key, node] of Object.entries(el.screens)) node.hidden = key !== name;
  if (state.screen !== name) window.scrollTo(0, 0);
  state.screen = name;
  if (name !== 'main') stopPolling();
}

function showLoading(text = 'Verbinde mit dem PC …', spinning = true) {
  if (el.loadingText) el.loadingText.textContent = text;
  if (el.loadingSpinner) el.loadingSpinner.hidden = !spinning;
  showScreen('loading');
}

function showPair(notice = '', error = '') {
  el.pairNotice.textContent = notice;
  el.pairNotice.hidden = !notice;
  setPairError(error);
  setPairBusy(false);
  if (!el.pairName.value.trim()) el.pairName.value = savedName();
  showScreen('pair');
}

function setPairError(text) {
  el.pairError.textContent = text;
  el.pairError.hidden = !text;
}

function setPairBusy(busy) {
  el.pairSubmit.disabled = busy;
  el.pairSubmit.textContent = busy ? 'Kopple …' : 'Koppeln';
}

function showPaired() {
  const pc = state.session ? state.session.pcName : 'PC';
  if (isStandalone()) {
    showMain();
    showToast('Gekoppelt ✓');
    return;
  }
  el.pairedPc.textContent = pc;
  el.pairedA2hs.hidden = false;
  showScreen('paired');
}

function showMain() {
  const s = state.session;
  el.mainPc.textContent = s ? s.pcName : 'PC';
  el.a2hsHint.hidden = isStandalone() || storeGet(STORE_A2HS_HIDDEN) === '1';
  showScreen('main');
  refreshHistory();
  startPolling();
}

function showToast(text, ms = 1800) {
  el.toast.textContent = text;
  el.toast.hidden = false;
  window.clearTimeout(state.toastTimer);
  state.toastTimer = window.setTimeout(() => {
    el.toast.hidden = true;
  }, ms);
}

// ---------------------------------------------------------------------------
// Start, Sitzung, Kopplung
// ---------------------------------------------------------------------------

function setSession(data) {
  state.session = {
    deviceId: str(data.deviceId),
    deviceName: str(data.deviceName) || savedName(),
    kind: str(data.kind) || 'web',
    pcName: str(data.pcName) || 'PC',
  };
  storeSet(STORE_PAIRED, '1');
}

/** Liest "#p=CODE" aus dem Hash. null = kein Kopplungslink. */
function readHashCode() {
  const hash = window.location.hash.replace(/^#/, '');
  if (!hash) return null;
  const params = new URLSearchParams(hash);
  return params.has('p') ? str(params.get('p')) : null;
}

async function start() {
  const code = readHashCode();
  if (code !== null) {
    // Code sofort aus der Adresszeile und dem Verlauf entfernen.
    window.history.replaceState(null, '', '/');
    const normalized = normalizeCode(code);
    if (!isValidCode(normalized)) {
      showPair('', 'Der Code im Link ist ungültig. Scanne den QR-Code nochmal oder gib den Code ein.');
      return;
    }
    await pairWith(normalized, savedName(), true);
    return;
  }
  await loadSession();
}

async function loadSession() {
  showLoading();
  let data;
  try {
    data = await api('GET', '/api/session', undefined, { auth: false, owner: loadSession });
  } catch (err) {
    if (err instanceof ApiError && err.status === 401) {
      const remembered = storeGet(STORE_PAIRED) === '1';
      showPair(remembered ? REPAIR_TEXT : '');
      return;
    }
    if (err instanceof NetworkError) {
      showLoading('Keine Verbindung zum PC.', false);
      showNetError(loadSession);
      return;
    }
    showLoading(err.message, false);
    showNetError(loadSession, err.message);
    return;
  }
  setSession(data);
  showMain();
}

async function pairWith(code, name, fromLink) {
  if (fromLink) showLoading('Kopple mit dem PC …');
  setPairError('');
  setPairBusy(true);
  try {
    const res = await api('POST', '/api/pair', { code, name }, { auth: false });
    hideNetError();
    // Den Token aus der Antwort behalten wir nicht: das HttpOnly-Cookie reicht.
    storeSet(STORE_NAME, name);
    state.session = {
      deviceId: str(res.deviceId),
      deviceName: name,
      kind: 'web',
      pcName: str(res.pcName) || 'PC',
    };
  } catch (err) {
    if (err instanceof NetworkError) {
      showPair();
      showNetError(() => pairWith(code, name, fromLink));
      return;
    }
    if (err instanceof ApiError && err.status === 401) {
      showPair(
        '',
        'Der Code stimmt nicht oder ist abgelaufen. Tippe am PC auf „Neuer Code“ und versuch es nochmal.',
      );
      return;
    }
    showPair('', err instanceof Error ? err.message : 'Koppeln hat nicht geklappt.');
    return;
  } finally {
    setPairBusy(false);
  }

  // Prüfen, ob das Cookie angekommen ist (z. B. „Alle Cookies blockieren“ in Safari).
  try {
    const session = await api('GET', '/api/session', undefined, { auth: false });
    setSession(session);
  } catch (err) {
    if (err instanceof ApiError && err.status === 401) {
      showPair(
        '',
        'Die Anmeldung wurde nicht gespeichert. Prüfe, ob in den Safari-Einstellungen „Alle Cookies blockieren“ aus ist.',
      );
      return;
    }
    // Netzwerk kurz weg: trotzdem weiter, der nächste Aufruf zeigt den Fehler.
    storeSet(STORE_PAIRED, '1');
  }
  el.pairCode.value = '';
  showPaired();
}

function onPairSubmit(event) {
  event.preventDefault();
  const code = normalizeCode(el.pairCode.value);
  if (!isValidCode(code)) {
    setPairError('Der Code hat 8 Zeichen aus Buchstaben und Ziffern, z. B. ABCD 2345.');
    el.pairCode.focus();
    return;
  }
  const name = normalizeName(el.pairName.value);
  el.pairName.value = name;
  el.pairNotice.hidden = true;
  pairWith(code, name, false);
}

// ---------------------------------------------------------------------------
// Text senden
// ---------------------------------------------------------------------------

function setTextStatus(text, kind) {
  window.clearTimeout(state.textStatusTimer);
  el.textStatus.textContent = text;
  el.textStatus.hidden = !text;
  el.textStatus.classList.toggle('is-ok', kind === 'ok');
  el.textStatus.classList.toggle('is-error', kind === 'error');
  if (kind === 'ok') {
    state.textStatusTimer = window.setTimeout(() => setTextStatus('', ''), 4000);
  }
}

async function sendText() {
  if (state.textBusy) return;
  const text = el.textInput.value;
  if (!text.trim()) {
    setTextStatus('Schreib erst etwas rein.', 'error');
    return;
  }
  // Der Server begrenzt den ganzen JSON-Body auf 1 MiB, also inklusive Escapes.
  if (utf8Length(JSON.stringify({ text })) > MAX_TEXT_BYTES) {
    setTextStatus('Der Text ist zu lang (höchstens 1 MB).', 'error');
    return;
  }
  state.textBusy = true;
  el.sendText.disabled = true;
  el.sendText.textContent = 'Sende …';
  setTextStatus('', '');
  try {
    const res = await api('POST', '/api/text', { text }, { owner: sendText });
    const kind = res.item ? str(res.item.kind) : '';
    if (el.textInput.value === text) el.textInput.value = '';
    setTextStatus(kind === 'link' ? 'Link gesendet ✓' : 'Gesendet ✓ – liegt in der Zwischenablage am PC.', 'ok');
    refreshHistory();
  } catch (err) {
    if (err instanceof AuthError) return;
    if (err instanceof NetworkError) {
      setTextStatus('Nicht gesendet.', 'error');
      showNetError(sendText);
    } else {
      setTextStatus(err instanceof Error ? err.message : 'Nicht gesendet.', 'error');
    }
  } finally {
    state.textBusy = false;
    el.sendText.disabled = false;
    el.sendText.textContent = 'An PC senden';
  }
}

// ---------------------------------------------------------------------------
// Fotos & Dateien – eine Datei pro Anfrage, nacheinander
// ---------------------------------------------------------------------------

function onFilesChosen() {
  const files = Array.from(el.fileInput.files || []);
  el.fileInput.value = '';
  if (!files.length) return;

  // Neue Auswahl ohne laufenden Upload: alte Liste ersetzen.
  if (!state.uploading) {
    state.uploads = [];
    el.uploadList.textContent = '';
  }
  for (const file of files) {
    const u = { id: randomId(), file, status: 'waiting', loaded: 0, error: '', refs: null };
    if (file.size > MAX_FILE_BYTES) {
      u.status = 'error';
      u.error = 'Zu groß (höchstens 2 GB).';
      u.final = true;
    }
    u.refs = buildUploadRow(u);
    el.uploadList.appendChild(u.refs.li);
    state.uploads.push(u);
    renderUpload(u);
  }
  el.uploadPanel.hidden = false;
  updateUploadOverall();
  runUploads();
}

function buildUploadRow(u) {
  const li = document.createElement('li');
  li.className = 'upload-item';
  li.dataset.id = u.id;

  const row = document.createElement('div');
  row.className = 'upload-row';
  const name = document.createElement('span');
  name.className = 'upload-name';
  name.textContent = u.file.name || 'Datei';
  const stateEl = document.createElement('span');
  stateEl.className = 'upload-state';
  row.append(name, stateEl);

  const bar = document.createElement('progress');
  bar.className = 'progress';
  bar.max = 1;
  bar.value = 0;
  bar.setAttribute('aria-label', 'Fortschritt ' + (u.file.name || 'Datei'));

  const err = document.createElement('p');
  err.className = 'upload-error';
  err.hidden = true;

  li.append(row, bar, err);
  return { li, stateEl, bar, err };
}

function renderUpload(u) {
  const { li, stateEl, bar, err } = u.refs;
  const total = u.file.size || 0;
  li.classList.toggle('is-done', u.status === 'done');
  li.classList.toggle('is-error', u.status === 'error');
  let label = '';
  let progress = 0;
  switch (u.status) {
    case 'waiting':
      label = formatSize(total);
      break;
    case 'sending':
      progress = total > 0 ? Math.min(1, u.loaded / total) : 0;
      label = total > 0 && u.loaded >= total ? 'Speichert …' : `${Math.floor(progress * 100)} %`;
      break;
    case 'done':
      progress = 1;
      label = 'Fertig ✓';
      break;
    case 'error':
      progress = total > 0 ? Math.min(1, u.loaded / total) : 0;
      label = 'Fehler';
      break;
    default:
      break;
  }
  stateEl.textContent = label;
  bar.value = progress;
  err.textContent = u.status === 'error' ? u.error : '';
  err.hidden = !(u.status === 'error' && u.error);
}

function updateUploadOverall() {
  const list = state.uploads;
  const total = list.length;
  const done = list.filter((u) => u.status === 'done').length;
  const failed = list.filter((u) => u.status === 'error').length;
  const retryable = list.filter((u) => u.status === 'error' && !u.final).length;

  if (state.uploading) {
    const idx = list.findIndex((u) => u.status === 'sending');
    const pos = idx >= 0 ? idx + 1 : done + failed + 1;
    el.uploadOverall.textContent = `${Math.min(pos, total)} von ${total}`;
  } else if (failed > 0) {
    el.uploadOverall.textContent = `${done} von ${total} gesendet · ${failed} fehlgeschlagen`;
  } else {
    el.uploadOverall.textContent = `${done} von ${total} gesendet ✓`;
  }
  el.uploadRetry.hidden = state.uploading || retryable === 0;
  el.uploadNote.hidden = !state.uploading;
}

async function runUploads() {
  if (state.uploading) return;
  state.uploading = true;
  updateUploadOverall();
  try {
    for (;;) {
      if (state.screen !== 'main') break;
      const next = state.uploads.find((u) => u.status === 'waiting');
      if (!next) break;
      const result = await uploadOne(next);
      if (result === 'auth' || result === 'network') {
        // Den Rest als „Nicht gesendet.“ markieren. So nimmt „Erneut senden“ ihn
        // später mit (nach dem Neu-Koppeln oder wenn das Netz wieder da ist).
        for (const u of state.uploads) {
          if (u.status === 'waiting') {
            u.status = 'error';
            u.error = 'Nicht gesendet.';
            renderUpload(u);
          }
        }
        if (result === 'network') showNetError(retryUploads);
        break;
      }
      updateUploadOverall();
    }
  } finally {
    state.uploading = false;
    updateUploadOverall();
    if (state.screen === 'main') refreshHistory();
  }
}

function retryUploads() {
  hideNetError();
  for (const u of state.uploads) {
    if (u.status === 'error' && !u.final) {
      u.status = 'waiting';
      u.loaded = 0;
      u.error = '';
      renderUpload(u);
    }
  }
  updateUploadOverall();
  runUploads();
}

/** Lädt genau eine Datei hoch. Ergebnis: 'ok' | 'error' | 'network' | 'auth'. */
function uploadOne(u) {
  return new Promise((resolve) => {
    u.status = 'sending';
    u.loaded = 0;
    u.error = '';
    renderUpload(u);
    updateUploadOverall();

    const xhr = new XMLHttpRequest();
    xhr.open('POST', '/api/upload');
    xhr.setRequestHeader('Accept', 'application/json');

    xhr.upload.onprogress = (ev) => {
      if (ev.lengthComputable && ev.total > 0) {
        // ev.total enthält den Multipart-Rahmen; auf die Dateigröße umrechnen.
        u.loaded = Math.round((ev.loaded / ev.total) * (u.file.size || 0));
      }
      renderUpload(u);
    };

    const failNetwork = () => {
      u.status = 'error';
      u.error = 'Verbindung abgebrochen.';
      renderUpload(u);
      resolve('network');
    };
    xhr.onerror = failNetwork;
    xhr.onabort = failNetwork;
    xhr.ontimeout = failNetwork;

    xhr.onload = () => {
      let data = null;
      try {
        data = xhr.responseText ? JSON.parse(xhr.responseText) : null;
      } catch {
        data = null;
      }
      if (xhr.status >= 200 && xhr.status < 300) {
        u.status = 'done';
        u.loaded = u.file.size || 0;
        renderUpload(u);
        if (state.netRetry === retryUploads) hideNetError();
        resolve('ok');
        return;
      }
      if (xhr.status === 401) {
        u.status = 'error';
        u.error = 'Nicht angemeldet.';
        renderUpload(u);
        onUnauthorized();
        resolve('auth');
        return;
      }
      u.status = 'error';
      u.error = apiErrorFrom(xhr.status, data).message;
      renderUpload(u);
      resolve('error');
    };

    const form = new FormData();
    form.append('file', u.file, u.file.name || 'datei');
    try {
      xhr.send(form);
    } catch {
      failNetwork();
    }
  });
}

// ---------------------------------------------------------------------------
// Verlauf
// ---------------------------------------------------------------------------

function startPolling() {
  stopPolling();
  state.pollTimer = window.setInterval(() => {
    if (document.visibilityState === 'visible' && state.screen === 'main') refreshHistory();
  }, POLL_MS);
}

function stopPolling() {
  if (state.pollTimer) window.clearInterval(state.pollTimer);
  state.pollTimer = 0;
}

async function refreshHistory() {
  if (state.screen !== 'main') return;
  refreshOutbox();
  if (state.historyLoading) {
    state.historyAgain = true;
    return;
  }
  state.historyLoading = true;
  try {
    const data = await api('GET', '/api/history', undefined, { owner: refreshHistory });
    renderHistory(Array.isArray(data.items) ? data.items : []);
  } catch (err) {
    if (err instanceof NetworkError) showNetError(refreshHistory);
    // AuthError: Kopplungsbildschirm ist schon da. Andere Fehler: beim nächsten Mal.
  } finally {
    state.historyLoading = false;
    if (state.historyAgain) {
      state.historyAgain = false;
      refreshHistory();
    }
  }
}

// ---------------------------------------------------------------------------
// Vom PC (Outbox)
// ---------------------------------------------------------------------------

async function refreshOutbox() {
  if (state.screen !== 'main' || state.outboxLoading) return;
  state.outboxLoading = true;
  try {
    const data = await api('GET', '/api/outbox', undefined, { owner: refreshOutbox });
    renderOutbox(Array.isArray(data.items) ? data.items : []);
  } catch {
    // Netzwerk- und Auth-Fehler zeigt schon refreshHistory an.
  } finally {
    state.outboxLoading = false;
  }
}

function renderOutbox(rawItems) {
  const items = rawItems.filter((it) => it && typeof it === 'object');
  const sig = items.map((it) => str(it.id) + (it.fetched === true ? '+' : '')).join('|');
  el.outboxEmpty.hidden = items.length > 0;
  el.outboxTitle.textContent = items.length > 0 ? `Vom PC (${items.length})` : 'Vom PC';
  if (sig === state.outboxSig) {
    for (const t of el.outboxList.querySelectorAll('time[data-iso]')) {
      t.textContent = relativeTime(t.dataset.iso);
    }
    return;
  }
  state.outboxSig = sig;
  const frag = document.createDocumentFragment();
  for (const item of items) frag.appendChild(buildOutboxItem(item));
  el.outboxList.textContent = '';
  el.outboxList.appendChild(frag);
}

function buildOutboxItem(item) {
  const id = str(item.id);
  const kind = str(item.kind);
  const li = document.createElement('li');
  li.className = 'history-item';
  const icon = document.createElement('div');
  icon.className = 'history-icon';
  icon.setAttribute('aria-hidden', 'true');
  const body = document.createElement('div');
  body.className = 'history-body';
  const meta = document.createElement('p');
  meta.className = 'history-meta';
  const actions = document.createElement('div');
  actions.className = 'history-actions outbox-actions';

  if (kind === 'file') {
    const name = str(item.fileName) || 'Datei';
    icon.textContent = fileIcon(name);
    const p = document.createElement('p');
    p.className = 'history-file';
    p.textContent = name;
    body.appendChild(p);
    const size = formatSize(item.size);
    if (size) meta.append(document.createTextNode(size + ' · '));
    if (item.fetched === true) meta.append(document.createTextNode('geladen · '));
    // Gleicher Origin: Safari schickt das HttpOnly-Cookie mit, der Token steht nie in der URL.
    const a = document.createElement('a');
    a.className = 'btn btn-small btn-secondary';
    a.href = '/api/outbox/' + encodeURIComponent(id) + '/file';
    a.setAttribute('download', name);
    a.textContent = 'Laden';
    a.addEventListener('click', () => window.setTimeout(refreshOutbox, 3000));
    actions.appendChild(a);
  } else {
    const value = kind === 'link' ? str(item.url) : str(item.text);
    if (kind === 'link') {
      icon.textContent = '🔗';
      const href = safeHttpUrl(value);
      if (href) {
        const a = document.createElement('a');
        a.className = 'history-link';
        a.href = href;
        a.target = '_blank';
        a.rel = 'noopener noreferrer';
        a.textContent = value;
        body.appendChild(a);
      } else {
        body.appendChild(buildTextPreview(id, value));
      }
    } else {
      icon.textContent = '📝';
      body.appendChild(buildTextPreview(id, value));
    }
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'btn btn-small btn-secondary';
    btn.textContent = 'Kopieren';
    // Synchron, kein await davor (sonst blockt iOS das Kopieren).
    btn.addEventListener('click', () => copyWithFeedback(btn, value));
    actions.appendChild(btn);
  }

  const time = document.createElement('time');
  const iso = str(item.createdAt);
  time.dataset.iso = iso;
  if (Number.isFinite(Date.parse(iso))) time.dateTime = iso;
  time.title = absoluteTime(iso);
  time.textContent = relativeTime(iso);
  meta.appendChild(time);
  body.appendChild(meta);

  const del = document.createElement('button');
  del.type = 'button';
  del.className = 'btn btn-small btn-plain outbox-remove';
  del.textContent = '✕';
  del.setAttribute('aria-label', 'Entfernen');
  del.addEventListener('click', async () => {
    del.disabled = true;
    try {
      await api('DELETE', '/api/outbox/' + encodeURIComponent(id));
    } catch {
      // Schon weg oder offline: die nächste Aktualisierung zeigt den echten Stand.
    }
    refreshOutbox();
  });
  actions.appendChild(del);

  li.append(icon, body, actions);
  return li;
}

function historySignature(items) {
  return items.map((it) => (it && typeof it === 'object' ? str(it.id) : '')).join('|');
}

function renderHistory(rawItems) {
  const items = rawItems.filter((it) => it && typeof it === 'object');
  const sig = historySignature(items);
  state.history = items;
  el.historyEmpty.hidden = items.length > 0;
  el.clearHistory.disabled = items.length === 0;

  if (sig === state.historySig) {
    // Nichts Neues: nur die Zeitangaben auffrischen.
    for (const t of el.historyList.querySelectorAll('time[data-iso]')) {
      t.textContent = relativeTime(t.dataset.iso);
    }
    return;
  }
  state.historySig = sig;

  const ids = new Set(items.map((it) => str(it.id)));
  for (const id of state.expanded) if (!ids.has(id)) state.expanded.delete(id);

  const frag = document.createDocumentFragment();
  for (const item of items) frag.appendChild(buildHistoryItem(item));
  el.historyList.textContent = '';
  el.historyList.appendChild(frag);
}

function fileIcon(name) {
  const m = /\.([a-z0-9]{1,8})$/i.exec(name);
  const ext = m ? m[1].toLowerCase() : '';
  if (['jpg', 'jpeg', 'png', 'heic', 'heif', 'gif', 'webp', 'tif', 'tiff', 'bmp', 'dng'].includes(ext)) return '🖼️';
  if (['mov', 'mp4', 'm4v', 'avi', 'mkv', 'webm', '3gp'].includes(ext)) return '🎬';
  if (['mp3', 'm4a', 'wav', 'aac', 'flac', 'ogg'].includes(ext)) return '🎵';
  if (ext === 'pdf') return '📕';
  if (['zip', 'rar', '7z', 'gz', 'tar'].includes(ext)) return '🗜️';
  return '📄';
}

function buildHistoryItem(item) {
  const id = str(item.id);
  const kind = str(item.kind);

  const li = document.createElement('li');
  li.className = 'history-item';

  const icon = document.createElement('div');
  icon.className = 'history-icon';
  icon.setAttribute('aria-hidden', 'true');

  const body = document.createElement('div');
  body.className = 'history-body';

  const meta = document.createElement('p');
  meta.className = 'history-meta';

  let copyValue = '';

  if (kind === 'file') {
    const name = str(item.fileName) || 'Datei';
    icon.textContent = fileIcon(name);
    const p = document.createElement('p');
    p.className = 'history-file';
    p.textContent = name;
    body.appendChild(p);
    const size = formatSize(item.size);
    if (size) meta.append(document.createTextNode(size + ' · '));
  } else if (kind === 'link') {
    const url = str(item.url) || str(item.text);
    icon.textContent = '🔗';
    const href = safeHttpUrl(url);
    if (href) {
      const a = document.createElement('a');
      a.className = 'history-link';
      a.href = href;
      a.target = '_blank';
      a.rel = 'noopener noreferrer';
      a.textContent = url;
      body.appendChild(a);
    } else {
      body.appendChild(buildTextPreview(id, url));
    }
    copyValue = url;
  } else {
    const text = str(item.text);
    icon.textContent = '📝';
    body.appendChild(buildTextPreview(id, text));
    copyValue = text;
  }

  const time = document.createElement('time');
  const iso = str(item.createdAt);
  time.dataset.iso = iso;
  if (Number.isFinite(Date.parse(iso))) time.dateTime = iso;
  time.title = absoluteTime(iso);
  time.textContent = relativeTime(iso);
  meta.appendChild(time);
  const device = str(item.deviceName);
  if (device) meta.append(document.createTextNode(' · ' + device));
  body.appendChild(meta);

  li.append(icon, body);

  if (copyValue) {
    const actions = document.createElement('div');
    actions.className = 'history-actions';
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'btn btn-small btn-secondary';
    btn.textContent = 'Kopieren';
    // Synchron, kein await davor (sonst blockt iOS das Kopieren).
    btn.addEventListener('click', () => copyWithFeedback(btn, copyValue));
    actions.appendChild(btn);
    li.appendChild(actions);
  }
  return li;
}

function buildTextPreview(id, text) {
  const p = document.createElement('p');
  p.className = 'history-text';
  p.textContent = text;
  if (state.expanded.has(id)) p.classList.add('is-expanded');
  p.addEventListener('click', () => {
    const open = p.classList.toggle('is-expanded');
    if (open) state.expanded.add(id);
    else state.expanded.delete(id);
  });
  return p;
}

async function clearHistory() {
  if (!window.confirm('Verlauf löschen? Empfangene Dateien bleiben auf dem PC.')) return;
  el.clearHistory.disabled = true;
  try {
    await api('DELETE', '/api/history', undefined, { owner: clearHistory });
    state.historySig = null;
    renderHistory([]);
    showToast('Verlauf gelöscht');
  } catch (err) {
    if (err instanceof NetworkError) showNetError(clearHistory);
    else if (!(err instanceof AuthError)) showToast(err.message, 3000);
  } finally {
    el.clearHistory.disabled = state.history.length === 0;
  }
}

// ---------------------------------------------------------------------------
// Einstellungen und Kurzbefehl
// ---------------------------------------------------------------------------

function openSettings() {
  const s = state.session;
  el.settingsDevice.textContent = s ? s.deviceName : '';
  el.settingsPc.textContent = s ? s.pcName : '';
  el.shortcutError.hidden = true;
  el.settings.hidden = false;
  document.body.classList.add('no-scroll');
  el.closeSettings.focus({ preventScroll: true });
}

function closeSettings() {
  el.settings.hidden = true;
  document.body.classList.remove('no-scroll');
  // Token nicht länger als nötig im DOM lassen.
  state.shortcut = null;
  el.shortcutUrl.textContent = '';
  el.shortcutToken.textContent = '';
  el.shortcutResult.hidden = true;
  el.shortcutError.hidden = true;
}

async function createShortcutToken() {
  el.shortcutCreate.disabled = true;
  el.shortcutCreate.textContent = 'Erzeuge Schlüssel …';
  el.shortcutError.hidden = true;
  try {
    const res = await api('POST', '/api/shortcut-token', { name: 'Kurzbefehl' });
    const token = str(res.token);
    const url = str(res.url);
    if (!token || !url) throw new ApiError(500, '', 'Antwort vom PC ist unvollständig.');
    state.shortcut = { url, token };
    el.shortcutUrl.textContent = url;
    el.shortcutToken.textContent = token;
    el.shortcutResult.hidden = false;
  } catch (err) {
    if (err instanceof AuthError) return;
    el.shortcutError.textContent = err instanceof NetworkError ? NET_ERROR_TEXT : err.message;
    el.shortcutError.hidden = false;
  } finally {
    el.shortcutCreate.disabled = false;
    el.shortcutCreate.textContent = 'Kurzbefehl einrichten';
  }
}

// ---------------------------------------------------------------------------
// Ereignisse
// ---------------------------------------------------------------------------

function wire() {
  el.netErrorRetry.addEventListener('click', () => {
    const retry = state.netRetry;
    hideNetError();
    if (retry) retry();
  });

  el.pairForm.addEventListener('submit', onPairSubmit);
  el.pairedContinue.addEventListener('click', () => showMain());

  el.sendText.addEventListener('click', () => sendText());
  // Enter im Textfeld macht nur einen Zeilenumbruch – gesendet wird per Button.

  el.fileInput.addEventListener('change', onFilesChosen);
  el.fileLabel.addEventListener('keydown', (ev) => {
    if (ev.key === 'Enter' || ev.key === ' ') {
      ev.preventDefault();
      el.fileInput.click();
    }
  });
  el.uploadRetry.addEventListener('click', retryUploads);

  el.clearHistory.addEventListener('click', clearHistory);

  el.a2hsDismiss.addEventListener('click', () => {
    storeSet(STORE_A2HS_HIDDEN, '1');
    el.a2hsHint.hidden = true;
  });

  el.openSettings.addEventListener('click', openSettings);
  el.closeSettings.addEventListener('click', closeSettings);
  el.settingsBackdrop.addEventListener('click', closeSettings);
  document.addEventListener('keydown', (ev) => {
    if (ev.key === 'Escape' && !el.settings.hidden) closeSettings();
  });
  el.shortcutCreate.addEventListener('click', createShortcutToken);
  el.copyShortcutUrl.addEventListener('click', () => {
    if (state.shortcut) copyWithFeedback(el.copyShortcutUrl, state.shortcut.url);
  });
  el.copyShortcutToken.addEventListener('click', () => {
    if (state.shortcut) copyWithFeedback(el.copyShortcutToken, state.shortcut.token);
  });
  el.repair.addEventListener('click', () => {
    closeSettings();
    showPair();
  });

  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState === 'visible' && state.screen === 'main') refreshHistory();
  });
  window.addEventListener('pageshow', (ev) => {
    if (ev.persisted && state.screen === 'main') refreshHistory();
  });
  // Erneut gescannter QR-Code, während die Seite offen ist.
  window.addEventListener('hashchange', () => {
    if (readHashCode() !== null) start();
  });
}

wire();
start();
