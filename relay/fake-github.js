// Enough of GitHub's issue API to test the relay without it.
export function fakeGitHub(onChange = () => {}) {
  const github = { issues: [], calls: 0, fail: false };
  github.fetch = async (url, init = {}) => {
    github.calls++;
    if (github.fail) return new Response('no', { status: 500 });
    const { pathname, searchParams } = new URL(url);
    const body = init.body && JSON.parse(init.body);
    const json = (value, status = 200) => new Response(JSON.stringify(value), { status });
    if (init.method === 'POST') {
      const issue = { number: github.issues.length + 1, created_at: new Date().toISOString(), ...body };
      github.issues.push(issue);
      onChange(github.issues);
      return json(issue, 201);
    }
    if (init.method === 'PATCH') {
      const issue = github.issues.find((i) => i.number === Number(pathname.split('/').pop()));
      Object.assign(issue, body);
      onChange(github.issues);
      return json(issue);
    }
    const label = searchParams.get('labels');
    const found = github.issues.filter((i) => !label || i.labels.includes(label));
    return json([...found].reverse().slice(0, 100));
  };
  return github;
}
