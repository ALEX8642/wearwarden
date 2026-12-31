// Turns the app's bug reports into issues. Anyone can post here, so every field is checked.
export const CODES = [
  'panic', 'unclean-stop', 'trace', 'pipe', 'save', 'history', 'update', 'config', 'data-folder',
  'service-unreachable', 'download', 'settings', 'notify', 'send',
];
const LIMIT_BYTES = 40960;
const NEW_PER_DAY = 20;

const LOCATION = /^(crates\/(core|service|tray)\/[a-z0-9_/]{1,60}\.rs:\d{1,6}|dependency|start|unknown)$/;
const whole = (v) => Number.isInteger(v) && v >= 0 && v <= 0xffffffff;
const match = (re) => (v) => typeof v === 'string' && re.test(v);

const fault = {
  part: (v) => v === 'service' || v === 'tray',
  code: (v) => CODES.includes(v),
  location: match(LOCATION),
  os_error: (v) => v === null || (Number.isInteger(v) && Math.abs(v) <= 0xffffffff),
  count: whole,
};
const head = {
  kind: match(/^(auto|manual|alert)$/),
  version: match(/^\d{1,3}\.\d{1,3}\.\d{1,3}$/),
  windows_build: whole,
};
const text = (most) => (v) => typeof v === 'string' && [...v].length <= most;
const list = (shape) => (v) => Array.isArray(v) && v.length <= 20 && v.every((x) => fits(x, shape));
const shapes = {
  auto: { ...head, ...fault },
  manual: {
    ...head,
    description: text(2000),
    parts: list({ name: match(/^[a-z ]{1,20}$/), ok: (v) => typeof v === 'boolean' }),
    errors: list(fault),
    // The app writes only "time words number", so nothing else is accepted.
    debug_log: (v) => v === null || (typeof v === 'string' && v.split('\n').every((l) => l === '' || /^\d+ [a-z ]{1,40} \d+$/.test(l))),
  },
  // An alert about some other program, sent by a person who saw all of it.
  alert: {
    ...head,
    program: match(/^[^\p{Cc}]{1,100}$/u),
    description: text(2000),
    contact: text(200),
    details: text(8000),
  },
};

function fits(value, shape) {
  if (typeof value !== 'object' || value === null || Array.isArray(value)) return false;
  const keys = Object.keys(value);
  return keys.length === Object.keys(shape).length && keys.every((k) => Object.hasOwn(shape, k) && shape[k](value[k]));
}

// A home or attacker holds a whole IPv6 /64, so that counts as one address.
function network(address) {
  if (!address.includes(':')) return address;
  const [head, tail] = address.split('::').map((half) => (half ? half.split(':') : []));
  const zeros = tail ? Array(Math.max(0, 8 - head.length - tail.length)).fill('0') : [];
  return [...head, ...zeros, ...(tail ?? [])].slice(0, 4).join(':');
}

// Text a person reviewing the issue would not see, but the triage agent would read.
const HIDDEN = /(?![\n\r\t])[\p{Cc}\p{Cf}\u{FE00}-\u{FE0F}\u{E0100}-\u{E01EF}]/gu;

// Indented text is shown as code: no mentions, links or markup.
const quote = (text) => text.split(/\r\n|\r|\n/).map((line) => `    ${line}`).join('\n');
const line = (e) => `- ${e.part}: ${e.code} at ${e.location}, error ${e.os_error ?? 'none'}, ${e.count} times`;
const about = (r) => `App ${r.version}, Windows build ${r.windows_build}`;

function manualBody(r) {
  return [
    about(r), '',
    'What went wrong:', '', quote(r.description.replace(HIDDEN, '') || '(nothing written)'), '',
    'Parts:', ...r.parts.map((p) => `- ${p.name}: ${p.ok ? 'working' : 'not working'}`), '',
    'Errors:', ...(r.errors.length ? r.errors.map(line) : ['- none']),
    ...(r.debug_log ? ['', 'Debug log:', '', quote(r.debug_log)] : []),
  ].join('\n');
}

function alertBody(r) {
  const said = (v) => quote(v.replace(HIDDEN, '') || '(nothing written)');
  return [
    about(r), '',
    'What the user says:', '', said(r.description), '',
    'Contact:', '', said(r.contact), '',
    'Details:', '', said(r.details),
  ].join('\n');
}

const autoBody = (r, reports) => `Reports: ${reports}\nLatest: ${about(r)}\n\n${line(r)}\n`;

const reply = (status, text) => new Response(text, { status });

export async function handle(request, env, fetch) {
  if (request.method !== 'POST') return reply(405, 'post only');
  // Browsers must ask before sending this type to another site, and are never allowed to.
  if (request.headers.get('Content-Type') !== 'application/json') return reply(415, 'json only');
  const address = network(request.headers.get('CF-Connecting-IP') ?? 'unknown');
  if (env.LIMIT && !(await env.LIMIT.limit({ key: address })).success) return reply(429, 'slow down');
  // Keeps a flood inside GitHub's hourly allowance. The app tries again later.
  if (env.LIMIT_ALL && !(await env.LIMIT_ALL.limit({ key: 'all' })).success) return reply(429, 'busy');
  if (Number(request.headers.get('Content-Length') ?? 0) > LIMIT_BYTES) return reply(413, 'too large');
  const bytes = await request.arrayBuffer();
  if (bytes.byteLength > LIMIT_BYTES) return reply(413, 'too large');
  let report;
  try {
    report = JSON.parse(new TextDecoder().decode(bytes));
  } catch {
    return reply(400, 'not a report');
  }
  const shape = Object.hasOwn(shapes, report?.kind) ? shapes[report.kind] : null;
  if (!shape || !fits(report, shape)) return reply(400, 'not a report');

  const github = async (path, method = 'GET', body) => {
    const response = await fetch(`https://api.github.com/repos/${env.REPO}/issues${path}`, {
      method,
      headers: {
        Authorization: `Bearer ${env.GITHUB_TOKEN}`,
        Accept: 'application/vnd.github+json',
        'User-Agent': 'wearwarden-relay',
      },
      body: body && JSON.stringify(body),
    });
    if (!response.ok) throw new Error(`github ${response.status}`);
    return response.json();
  };

  try {
    const recent = await github('?state=all&per_page=100&sort=created&direction=desc');
    // The version is part of the title, so a bug that comes back after its issue was closed is new.
    const title =
      report.kind === 'auto'
        ? `[auto] ${report.version}: ${report.code} at ${report.location}`
        : report.kind === 'alert'
          ? `[alert] ${report.program.replace(HIDDEN, '')}`
          : `[report] ${report.version}, Windows ${report.windows_build}`;
    if (report.kind === 'auto') {
      const same = (await github('?state=all&labels=auto&per_page=100')).find((i) => i.title === title);
      if (same) {
        const reports = Number(/Reports: (\d+)/.exec(same.body)?.[1] ?? 1) + 1;
        await github(`/${same.number}`, 'PATCH', { body: autoBody(report, reports) });
        return reply(200, 'counted');
      }
    }
    const since = Date.now() - 86_400_000;
    if (recent.filter((i) => Date.parse(i.created_at) > since).length >= NEW_PER_DAY) return reply(429, 'full for today');
    await github('', 'POST', {
      title,
      body: report.kind === 'auto' ? autoBody(report, 1) : report.kind === 'alert' ? alertBody(report) : manualBody(report),
      labels: [report.kind],
    });
    return reply(201, 'filed');
  } catch {
    return reply(502, 'could not file');
  }
}

export default { fetch: (request, env) => handle(request, env, fetch) };
