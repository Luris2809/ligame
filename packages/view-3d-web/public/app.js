import * as THREE from '/vendor/three.module.js';

const viewport = document.getElementById('viewport');
const statusEl = document.getElementById('status');
const coordsEl = document.getElementById('coords');
const camCoordsEl = document.getElementById('cam-coords');

const scene = new THREE.Scene();
scene.background = new THREE.Color('#0f172a');

const camera = new THREE.PerspectiveCamera(
  60,
  window.innerWidth / window.innerHeight,
  0.1,
  500
);
camera.position.set(0, 6, 10);
camera.lookAt(0, 0.5, 0);

const renderer = new THREE.WebGLRenderer({ antialias: true });
renderer.setSize(window.innerWidth, window.innerHeight);
renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
renderer.shadowMap.enabled = true;
viewport.appendChild(renderer.domElement);

const hemiLight = new THREE.HemisphereLight(0xf8fafc, 0x1e293b, 0.9);
scene.add(hemiLight);

const dirLight = new THREE.DirectionalLight(0xffffff, 1.1);
dirLight.position.set(8, 16, 10);
dirLight.castShadow = true;
dirLight.shadow.mapSize.width = 1024;
dirLight.shadow.mapSize.height = 1024;
scene.add(dirLight);

const grid = new THREE.GridHelper(20, 20, 0x64748b, 0x1e293b);
grid.position.y = 0.002;
scene.add(grid);

window.addEventListener('resize', () => {
  camera.aspect = window.innerWidth / window.innerHeight;
  camera.updateProjectionMatrix();
  renderer.setSize(window.innerWidth, window.innerHeight);
});

const entities = {};
const meshes = new Map();

function buildGeometry(meshSpec) {
  const kind = meshSpec.kind || 'box';
  const size = Array.isArray(meshSpec.size) ? meshSpec.size : [1, 1, 1];
  const sx = Number(size[0] ?? 1);
  const sy = Number(size[1] ?? 1);
  const sz = Number(size[2] ?? 1);

  if (kind === 'plane') {
    const thickness = Math.max(sy, 0.05);
    const geom = new THREE.BoxGeometry(sx, thickness, sz);
    geom.translate(0, -thickness / 2, 0);
    return geom;
  }
  if (kind === 'sphere') {
    const geom = new THREE.SphereGeometry(0.5, 24, 16);
    geom.scale(sx, sy, sz);
    return geom;
  }
  return new THREE.BoxGeometry(sx, sy, sz);
}

function syncEntityMesh(id) {
  const comp = entities[id];
  const meshSpec = comp && comp['std.mesh.v1'];

  if (!meshSpec) {
    const existing = meshes.get(id);
    if (existing) {
      scene.remove(existing.mesh);
      existing.mesh.geometry.dispose();
      existing.mesh.material.dispose();
      meshes.delete(id);
    }
    return;
  }

  const signature = JSON.stringify({
    kind: meshSpec.kind || 'box',
    size: meshSpec.size || [1, 1, 1],
  });
  let record = meshes.get(id);

  if (!record || record.signature !== signature) {
    if (record) {
      scene.remove(record.mesh);
      record.mesh.geometry.dispose();
      record.mesh.material.dispose();
    }
    const geometry = buildGeometry(meshSpec);
    const material = new THREE.MeshStandardMaterial({
      color: meshSpec.color || '#ffffff',
      roughness: 0.65,
      metalness: 0.1,
    });
    const mesh = new THREE.Mesh(geometry, material);
    mesh.castShadow = meshSpec.kind !== 'plane';
    mesh.receiveShadow = true;
    scene.add(mesh);
    record = { mesh, signature };
    meshes.set(id, record);
  } else if (meshSpec.color) {
    record.mesh.material.color.set(meshSpec.color);
  }

  const tf = comp['std.transform.v1'];
  if (tf) {
    const pos = tf.pos || [0, 0, 0];
    const rot = tf.rot || [0, 0, 0];
    const scale = tf.scale || [1, 1, 1];
    record.mesh.position.set(Number(pos[0] || 0), Number(pos[1] || 0), Number(pos[2] || 0));
    record.mesh.rotation.set(
      THREE.MathUtils.degToRad(Number(rot[0] || 0)),
      THREE.MathUtils.degToRad(Number(rot[1] || 0)),
      THREE.MathUtils.degToRad(Number(rot[2] || 0))
    );
    record.mesh.scale.set(
      Number(scale[0] ?? 1),
      Number(scale[1] ?? 1),
      Number(scale[2] ?? 1)
    );
  }
}

function syncAllMeshes() {
  for (const id of Array.from(meshes.keys())) {
    if (!entities[id]) {
      syncEntityMesh(id);
    }
  }
  for (const id of Object.keys(entities)) {
    syncEntityMesh(id);
  }
}

function syncCameraAndHud() {
  let activeCamId = null;
  for (const [id, comp] of Object.entries(entities)) {
    const cam = comp['std.camera.v1'];
    if (cam && cam.active) {
      activeCamId = id;
      const fov = Number(cam.fov_deg || 60);
      if (Math.abs(camera.fov - fov) > 0.01) {
        camera.fov = fov;
        camera.updateProjectionMatrix();
      }
      const tf = comp['std.transform.v1'];
      if (tf && Array.isArray(tf.pos)) {
        camera.position.set(
          Number(tf.pos[0] || 0),
          Number(tf.pos[1] || 0),
          Number(tf.pos[2] || 0)
        );
      }
      if (Array.isArray(cam.look_at)) {
        camera.lookAt(
          Number(cam.look_at[0] || 0),
          Number(cam.look_at[1] || 0),
          Number(cam.look_at[2] || 0)
        );
      }
      break;
    }
  }

  const playerTf = entities.player && entities.player['std.transform.v1'];
  if (playerTf && Array.isArray(playerTf.pos)) {
    const [x, y, z] = playerTf.pos.map((v) => Number(v).toFixed(2));
    coordsEl.textContent = `Player: [${x}, ${y}, ${z}]`;
  } else {
    coordsEl.textContent = 'Player: -';
  }

  if (activeCamId) {
    const cPos = camera.position;
    camCoordsEl.textContent = `Camera (${activeCamId}): [${cPos.x.toFixed(2)}, ${cPos.y.toFixed(2)}, ${cPos.z.toFixed(2)}]`;
  } else {
    camCoordsEl.textContent = 'Camera: default';
  }
}

let ws = null;
const heldKeys = new Set();

function sendKey(code, down) {
  if (ws && ws.readyState === WebSocket.OPEN) {
    ws.send(JSON.stringify({ op: 'key', code, down }));
  }
}

const PREVENT_DEFAULT_CODES = new Set([
  'ArrowUp',
  'ArrowDown',
  'ArrowLeft',
  'ArrowRight',
  'Space',
]);

window.addEventListener('keydown', (e) => {
  if (PREVENT_DEFAULT_CODES.has(e.code)) {
    e.preventDefault();
  }
  if (e.repeat || heldKeys.has(e.code)) return;
  heldKeys.add(e.code);
  sendKey(e.code, true);
});

window.addEventListener('keyup', (e) => {
  if (!heldKeys.has(e.code)) return;
  heldKeys.delete(e.code);
  sendKey(e.code, false);
});

window.addEventListener('blur', () => {
  for (const code of Array.from(heldKeys)) {
    heldKeys.delete(code);
    sendKey(code, false);
  }
});

function connectWs() {
  const proto = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
  ws = new WebSocket(`${proto}//${window.location.host}`);

  ws.addEventListener('open', () => {
    statusEl.textContent = 'Status: Connected';
  });

  ws.addEventListener('message', (event) => {
    let msg;
    try {
      msg = JSON.parse(event.data);
    } catch (_) {
      return;
    }

    if (msg.op === 'snapshot') {
      for (const k of Object.keys(entities)) delete entities[k];
      if (msg.entities && typeof msg.entities === 'object') {
        Object.assign(entities, msg.entities);
      }
      syncAllMeshes();
      syncCameraAndHud();
    } else if (msg.op === 'patch') {
      if (!entities[msg.entity]) entities[msg.entity] = {};
      entities[msg.entity][msg.component] = msg.value;
      syncEntityMesh(msg.entity);
      syncCameraAndHud();
    } else if (msg.op === 'removed') {
      if (entities[msg.entity]) {
        if (msg.component) {
          delete entities[msg.entity][msg.component];
          if (Object.keys(entities[msg.entity]).length === 0) {
            delete entities[msg.entity];
          }
        } else {
          delete entities[msg.entity];
        }
        syncEntityMesh(msg.entity);
        syncCameraAndHud();
      }
    }
  });

  ws.addEventListener('close', () => {
    statusEl.textContent = 'Status: Reconnecting...';
    setTimeout(connectWs, 500);
  });
}

connectWs();

function animate() {
  requestAnimationFrame(animate);
  renderer.render(scene, camera);
}
animate();
