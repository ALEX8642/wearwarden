// A local stand-in for testing the app: the real relay with a pretend GitHub that writes a file.
// usage: node dev-server.js <host> <port> <issues.json>
import http from 'node:http';
import fs from 'node:fs';
import { handle } from './relay.js';
import { fakeGitHub } from './fake-github.js';

const [host, port, out] = process.argv.slice(2);
const github = fakeGitHub((issues) => fs.writeFileSync(out, JSON.stringify(issues, null, 2)));

http
  .createServer(async (req, res) => {
    const chunks = [];
    let size = 0;
    for await (const chunk of req) {
      size += chunk.length;
      if (size > 65536) return req.destroy();
      chunks.push(chunk);
    }
    const request = new Request(`http://${host}/`, {
      method: req.method,
      headers: { 'Content-Type': req.headers['content-type'] ?? '' },
      body: ['GET', 'HEAD'].includes(req.method) ? undefined : Buffer.concat(chunks),
    });
    const response = await handle(request, { REPO: 'local/test', GITHUB_TOKEN: 'none' }, github.fetch);
    console.log(new Date().toISOString(), req.method, response.status);
    res.writeHead(response.status).end(await response.text());
  })
  .listen(Number(port), host);
