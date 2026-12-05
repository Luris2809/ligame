'use strict';

const fs = require('fs');
const http = require('http');
const net = require('net');
const path = require('path');
const { WebSocketServer, WebSocket } = require('ws');

const RIG_ADDR = process.env.RIG_ADDR || '127.0.0.1:7700';
const RIG_MODULE = process.env.RIG_MODULE || 'view-3d-web';
const WEB_PORT = Number(process.env.RIG_WEB_PORT || 8080);

const PUBLIC_DIR = path.join(__dirname, 'public');
const THREE_BUILD_DIR = path.join(__dirname, 'node_modules', 'three', 'build');

function parseHostPort(raw) {
  const clean = raw.replace(/^tcp:\/\//, '').trim();
  const idx = clean.lastIndexOf(':');
  if (idx === -1) throw new Error(`Invalid RIG_ADDR: ${raw}`);
  return {
    host: clean.slice(0, idx),
    port: Number(clean.slice(idx + 1)),
  };
}

let entities = {};
let rigSocket = null;
let connectedToCore = false;
const wsClients = new Set();

function broadcastWs(obj) {
  const data = JSON.stringify(obj);
  for (const ws of wsClients) {
    if (ws.readyState === WebSocket.OPEN) {
      ws.send(data);
    }
  }
}

function sendRig(obj) {
  if (rigSocket && !rigSocket.destroyed) {
    rigSocket.write(JSON.stringify(obj) + '\n');
  }
}

function handleCoreMessage(msg) {
  if (msg.op === 'snapshot') {
    entities = msg.entities && typeof msg.entities === 'object' ? msg.entities : {};
    broadcastWs({ op: 'snapshot', entities });
  } else if (msg.op === 'patch') {
    const { entity, component, value } = msg;
    if (entity && component) {
      if (!entities[entity]) entities[entity] = {};
      entities[entity][component] = value;
      broadcastWs({ op: 'patch', entity, component, value });
    }
  } else if (msg.op === 'removed') {
    const { entity, component } = msg;
    if (entity && entities[entity]) {
      if (component) {
        delete entities[entity][component];
        if (Object.keys(entities[entity]).length === 0) {
          delete entities[entity];
        }
      } else {
        delete entities[entity];
      }
      broadcastWs({ op: 'removed', entity, component: component || null });
    }
  }
}

function connectRig(retriesLeft = 100) {
  const { host, port } = parseHostPort(RIG_ADDR);
  const sock = net.createConnection({ host, port });
  sock.setNoDelay(true);
  let buf = '';
  let everConnected = false;

  sock.on('connect', () => {
    everConnected = true;
    connectedToCore = true;
    rigSocket = sock;
    sendRig({
      op: 'hello',
      module: RIG_MODULE,
      version: '0.1.0',
      sub: ['std.transform.v1', 'std.mesh.v1', 'std.camera.v1'],
    });
  });

  sock.on('data', (chunk) => {
    buf += chunk.toString('utf8');
    let nl;
    while ((nl = buf.indexOf('\n')) !== -1) {
      const line = buf.slice(0, nl).trim();
      buf = buf.slice(nl + 1);
      if (!line) continue;
      try {
        handleCoreMessage(JSON.parse(line));
      } catch (_) {
        // ignore malformed line
      }
    }
  });

  sock.on('error', () => {
    if (!everConnected && retriesLeft > 0) {
      setTimeout(() => connectRig(retriesLeft - 1), 50);
    }
  });

  sock.on('close', () => {
    connectedToCore = false;
    if (rigSocket === sock) {
      rigSocket = null;
    }
    if (everConnected) {
      process.exit(0);
    }
  });
}

function serveFile(res, filePath, contentType) {
  fs.readFile(filePath, (err, data) => {
    if (err) {
      res.writeHead(404, { 'Content-Type': 'text/plain; charset=utf-8' });
      res.end('Not found');
      return;
    }
    res.writeHead(200, { 'Content-Type': contentType, 'Cache-Control': 'no-store' });
    res.end(data);
  });
}

const server = http.createServer((req, res) => {
  const urlPath = (req.url || '/').split('?')[0];
  if (urlPath === '/' || urlPath === '/index.html') {
    serveFile(res, path.join(PUBLIC_DIR, 'index.html'), 'text/html; charset=utf-8');
  } else if (urlPath === '/app.js') {
    serveFile(res, path.join(PUBLIC_DIR, 'app.js'), 'application/javascript; charset=utf-8');
  } else if (urlPath.startsWith('/vendor/')) {
    const fileName = path.basename(urlPath);
    if (!fileName.endsWith('.js')) {
      res.writeHead(403, { 'Content-Type': 'text/plain' });
      res.end('Forbidden');
      return;
    }
    serveFile(res, path.join(THREE_BUILD_DIR, fileName), 'application/javascript; charset=utf-8');
  } else {
    res.writeHead(404, { 'Content-Type': 'text/plain' });
    res.end('Not found');
  }
});

const wss = new WebSocketServer({ server });

wss.on('connection', (ws) => {
  wsClients.add(ws);
  ws.send(JSON.stringify({ op: 'snapshot', entities, coreConnected: connectedToCore }));

  ws.on('message', (raw) => {
    try {
      const msg = JSON.parse(raw.toString('utf8'));
      if (msg && msg.op === 'key' && typeof msg.code === 'string') {
        sendRig({
          op: 'emit',
          topic: 'sys.key',
          payload: { code: msg.code, down: Boolean(msg.down) },
        });
      }
    } catch (_) {
      // ignore invalid ws payload
    }
  });

  ws.on('close', () => {
    wsClients.delete(ws);
  });
});

connectRig();

server.listen(WEB_PORT, '0.0.0.0', () => {
  console.log(`view-3d-web listening at http://localhost:${WEB_PORT}`);
});
