// Turns the app's bug reports into issues. Anyone can post here, so every field is checked.
export const CODES = [
  'panic', 'unclean-stop', 'trace', 'pipe', 'save', 'history', 'update', 'config', 'data-folder',
  'service-unreachable', 'download', 'settings', 'notify', 'send',
];
const LIMIT_BYTES = 16384;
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
  kind: match(/^(auto|manual)$/),
  version: match(/^\d{1,3}\.\d{1,3}\.\d{1,3}$/),
  windows_build: whole,
};
const list = (shape) => (v) => Array.isArray(v) && v.length <= 20 && v.every((x) => fits(x, shape));
const shapes = {
  auto: { ...head, ...fault },
  manual: {
    ...head,
    description: (v) => typeof v === 'string' && [...v].length <= 2000,
    parts: list({ name: match(/^[a-z ]{1,20}$/), ok: (v) => typeof v === 'boolean' }),
    errors: list(fault),
    // The app writes only "time words number", so nothing else is accepted.
    debug_log: (v) => v === null || (typeof v === 'string' && v.split('\n').every((l) => l === '' || /^\d+ [a-z ]{1,40} \d+$/.test(l))),
  },
};

function fits(value, shape) {
  if (typeof value !== 'object' || value === null || Array.isArray(value)) return false;
  const keys = Object.keys(value);
  return keys.length === Object.keys(shape).length && keys.every((k) => Object.hasOwn(shape, k) && shape[k](value[k]));
}

// Indented text is shown as code: no mentions, links or markup.
const quote = (text) => text.split(/\r\n|\r|\n/).map((line) => `    ${line}`).join('\n');
const line = (e) => `- ${e.part}: ${e.code} at ${e.location}, error ${e.os_error ?? 'none'}, ${e.count} times`;
const about = (r) => `App ${r.version}, Windows build ${r.windows_build}`;

function manualBody(r) {
  return [
    about(r), '',
    'What went wrong:', '', quote(r.description || '(nothing written)'), '',
    'Parts:', ...r.parts.map((p) => `- ${p.name}: ${p.ok ? 'working' : 'not working'}`), '',
    'Errors:', ...(r.errors.length ? r.errors.map(line) : ['- none']),
    ...(r.debug_log ? ['', 'Debug log:', '', quote(r.debug_log)] : []),
  ].join('\n');
}

const autoBody = (r, reports) => `Reports: ${reports}\nLatest: ${about(r)}\n\n${line(r)}\n`;

const reply = (status, text) => new Response(text, { status });

export async function handle(request, env, fetch) {
  if (request.method !== 'POST') return reply(405, 'post only');
  const address = request.headers.get('CF-Connecting-IP') ?? 'unknown';
  if (env.LIMIT && !(await env.LIMIT.limit({ key: address })).success) return reply(429, 'slow down');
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
    const title =
      report.kind === 'auto'
        ? `[auto] ${report.code} at ${report.location}`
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
      body: report.kind === 'auto' ? autoBody(report, 1) : manualBody(report),
      labels: [report.kind],
    });
    return reply(201, 'filed');
  } catch {
    return reply(502, 'could not file');
  }
}

export default { fetch: (request, env) => handle(request, env, fetch) };
