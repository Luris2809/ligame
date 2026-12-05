import copy
import json
import os
import socket
import sys
import time


DEFAULT_OFFSET = [0.0, 5.5, 10.0]
EPS = 1e-4


def parse_host_port(addr: str) -> tuple[str, int]:
    clean = addr.removeprefix("tcp://").strip()
    host, port_str = clean.rsplit(":", 1)
    return host, int(port_str)


def connect_with_retry(addr: str) -> socket.socket:
    host, port = parse_host_port(addr)
    deadline = time.monotonic() + 5.0
    while True:
        try:
            sock = socket.create_connection((host, port), timeout=5.0)
            sock.settimeout(None)
            sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
            return sock
        except OSError as exc:
            if time.monotonic() >= deadline:
                raise RuntimeError(f"cam-follow failed to connect to {host}:{port}: {exc}") from exc
            time.sleep(0.05)


def send_msg(sock: socket.socket, msg: dict) -> None:
    line = json.dumps(msg, separators=(",", ":")) + "\n"
    sock.sendall(line.encode("utf-8"))


def vec3_diff_exceeds(a: list[float], b: list[float]) -> bool:
    return any(abs(float(x) - float(y)) > EPS for x, y in zip(a, b))


def vec3_norm(v: list[float]) -> float:
    return sum(float(x) * float(x) for x in v) ** 0.5


class CameraTracker:
    def __init__(self, sock: socket.socket) -> None:
        self.sock = sock
        self.transforms: dict[str, dict] = {}
        self.cameras: dict[str, dict] = {}
        self.targets: dict[str, str] = {}
        self.offsets: dict[str, list[float]] = {}

    def apply_component(self, entity: str, comp: str, val: object) -> None:
        if comp == "std.transform.v1" and isinstance(val, dict):
            self.transforms[entity] = val
        elif comp == "std.camera.v1" and isinstance(val, dict):
            self.cameras[entity] = val
        elif comp == "cam.target" and isinstance(val, str):
            self.targets[entity] = val

    def remove_component(self, entity: str, comp: str | None) -> None:
        if comp is None or comp == "std.transform.v1":
            self.transforms.pop(entity, None)
        if comp is None or comp == "std.camera.v1":
            self.cameras.pop(entity, None)
        if comp is None or comp == "cam.target":
            self.targets.pop(entity, None)
            self.offsets.pop(entity, None)

    def ensure_offset(self, cam_id: str, target_id: str) -> list[float]:
        if cam_id in self.offsets:
            return self.offsets[cam_id]
        cam_tf = self.transforms.get(cam_id)
        tgt_tf = self.transforms.get(target_id)
        if cam_tf and tgt_tf:
            cam_pos = cam_tf.get("pos", [0.0, 0.0, 0.0])
            tgt_pos = tgt_tf.get("pos", [0.0, 0.0, 0.0])
            diff = [float(cam_pos[i]) - float(tgt_pos[i]) for i in range(3)]
            if vec3_norm(diff) > EPS:
                self.offsets[cam_id] = diff
                return diff
        self.offsets[cam_id] = list(DEFAULT_OFFSET)
        return self.offsets[cam_id]

    def sync_camera(self, cam_id: str) -> None:
        target_id = self.targets.get(cam_id)
        if not target_id:
            return
        tgt_tf = self.transforms.get(target_id)
        if not tgt_tf or "pos" not in tgt_tf:
            return

        tgt_pos = [float(v) for v in tgt_tf["pos"]]
        offset = self.ensure_offset(cam_id, target_id)
        desired_pos = [tgt_pos[i] + offset[i] for i in range(3)]

        cam_tf = copy.deepcopy(
            self.transforms.get(
                cam_id,
                {"pos": [0.0, 0.0, 0.0], "rot": [0.0, 0.0, 0.0], "scale": [1.0, 1.0, 1.0]},
            )
        )
        cur_pos = [float(v) for v in cam_tf.get("pos", [0.0, 0.0, 0.0])]
        if vec3_diff_exceeds(cur_pos, desired_pos):
            cam_tf["pos"] = desired_pos
            self.transforms[cam_id] = cam_tf
            send_msg(
                self.sock,
                {
                    "op": "set",
                    "entity": cam_id,
                    "component": "std.transform.v1",
                    "value": cam_tf,
                },
            )

        if cam_id in self.cameras:
            cam_cfg = copy.deepcopy(self.cameras[cam_id])
            cur_look = [float(v) for v in cam_cfg.get("look_at", [0.0, 0.0, 0.0])]
            if vec3_diff_exceeds(cur_look, tgt_pos):
                cam_cfg["look_at"] = tgt_pos
                self.cameras[cam_id] = cam_cfg
                send_msg(
                    self.sock,
                    {
                        "op": "set",
                        "entity": cam_id,
                        "component": "std.camera.v1",
                        "value": cam_cfg,
                    },
                )

    def sync_for_target(self, target_id: str) -> None:
        for cam_id, tgt in list(self.targets.items()):
            if tgt == target_id:
                self.sync_camera(cam_id)

    def sync_all(self) -> None:
        for cam_id in list(self.targets.keys()):
            self.sync_camera(cam_id)


def main() -> None:
    addr = os.environ.get("RIG_ADDR", "127.0.0.1:7700")
    module = os.environ.get("RIG_MODULE", "cam-follow")

    sock = connect_with_retry(addr)
    reader = sock.makefile("r", encoding="utf-8")

    send_msg(
        sock,
        {
            "op": "hello",
            "module": module,
            "version": "0.1.0",
            "sub": ["std.transform.v1", "std.camera.v1", "cam.target"],
        },
    )

    tracker = CameraTracker(sock)
    try:
        for line in reader:
            raw = line.strip()
            if not raw:
                continue
            try:
                msg = json.loads(raw)
            except json.JSONDecodeError:
                continue

            op = msg.get("op")
            if op == "snapshot":
                tracker.transforms.clear()
                tracker.cameras.clear()
                tracker.targets.clear()
                tracker.offsets.clear()
                entities = msg.get("entities") or {}
                for entity, comps in entities.items():
                    if isinstance(comps, dict):
                        for comp, val in comps.items():
                            tracker.apply_component(entity, comp, val)
                tracker.sync_all()
            elif op == "patch":
                entity = msg.get("entity")
                comp = msg.get("component")
                val = msg.get("value")
                if isinstance(entity, str) and isinstance(comp, str):
                    tracker.apply_component(entity, comp, val)
                    if comp == "std.transform.v1":
                        tracker.sync_for_target(entity)
                    elif comp in ("cam.target", "std.camera.v1"):
                        tracker.sync_camera(entity)
            elif op == "removed":
                entity = msg.get("entity")
                comp = msg.get("component")
                if isinstance(entity, str):
                    tracker.remove_component(entity, comp if isinstance(comp, str) else None)
    except (BrokenPipeError, ConnectionResetError, OSError):
        pass
    finally:
        try:
            sock.close()
        except OSError:
            pass


if __name__ == "__main__":
    try:
        main()
    except KeyboardInterrupt:
        sys.exit(0)
