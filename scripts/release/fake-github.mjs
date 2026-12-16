// Test-only in-memory GitHub for github.mjs: the release, tag and asset
// endpoints it uses, with pagination, auth and injectable failures.
// Used by github.test.mjs and by the CI dry run; never by release.yml.
import http from "node:http";

export async function startFakeGitHub({ repo, token, releases = [], tags = [], fail = {} }) {
  const state = { releases: releases.map((r, i) => ({ id: i + 1, assets: [], ...r })), tags };
  let nextId = 1000;
  const server = http.createServer(async (req, res) => {
    const chunks = [];
    for await (const chunk of req) chunks.push(chunk);
    const body = Buffer.concat(chunks);
    const url = new URL(req.url, "http://127.0.0.1");
    const send = (status, json) => {
      res.writeHead(status, { "Content-Type": "application/json" });
      res.end(JSON.stringify(json));
    };
    const key = `${req.method} ${url.pathname}`;
    if (fail[key]) return send(fail[key], { message: "injected failure" });
    if (req.headers.authorization !== `Bearer ${token}`) return send(401, { message: "auth" });

    const page = (items) => {
      const size = Number(url.searchParams.get("per_page") ?? 30);
      const number = Number(url.searchParams.get("page") ?? 1);
      return items.slice((number - 1) * size, number * size);
    };
    const prefix = `/repos/${repo}`;
    const path = url.pathname.startsWith(prefix) ? url.pathname.slice(prefix.length) : null;
    let match;
    if (path === null) return send(404, { message: "Not Found" });
    if (req.method === "GET" && (match = /^\/git\/matching-refs\/tags\/(.+)$/.exec(path))) {
      const refs = state.tags
        .filter((tag) => tag.startsWith(match[1]))
        .map((tag) => ({ ref: `refs/tags/${tag}` }));
      return send(200, page(refs));
    }
    if (req.method === "GET" && path === "/releases") return send(200, page(state.releases));
    if (req.method === "POST" && path === "/releases") {
      const fields = JSON.parse(body.toString());
      const release = { id: nextId++, ...fields, assets: [] };
      state.releases.unshift(release);
      return send(201, release);
    }
    if ((match = /^\/releases\/(\d+)(\/assets)?$/.exec(path))) {
      const release = state.releases.find((r) => r.id === Number(match[1]));
      if (!release) return send(404, { message: "Not Found" });
      if (req.method === "GET" && !match[2]) return send(200, release);
      if (req.method === "POST" && match[2]) {
        const id = nextId++;
        const asset = {
          id,
          name: url.searchParams.get("name"),
          state: "uploaded",
          size: body.length,
          url: `${base}${prefix}/releases/assets/${id}`,
        };
        release.assets.push(asset);
        state.uploads ??= {};
        state.uploads[asset.name] = body;
        return send(201, asset);
      }
    }
    return send(404, { message: "Not Found" });
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
  const base = `http://127.0.0.1:${server.address().port}`;
  return {
    base,
    state,
    close: () => new Promise((resolve) => server.close(resolve)),
  };
}
