import json
import math
import os
import socket
import sys
import time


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
                raise RuntimeError(f"input-kbd failed to connect to {host}:{port}: {exc}") from exc
            time.sleep(0.05)


def send_msg(sock: socket.socket, msg: dict) -> None:
    line = json.dumps(msg, separators=(",", ":")) + "\n"
    sock.sendall(line.encode("utf-8"))


def compute_move(pressed: set[str]) -> list[float]:
    x = 0.0
    z = 0.0
    if "KeyD" in pressed or "ArrowRight" in pressed:
        x += 1.0
    if "KeyA" in pressed or "ArrowLeft" in pressed:
        x -= 1.0
    if "KeyS" in pressed or "ArrowDown" in pressed:
        z += 1.0
    if "KeyW" in pressed or "ArrowUp" in pressed:
        z -= 1.0

    mag = math.hypot(x, z)
    if mag > 0.0:
        x /= mag
        z /= mag
    return [round(x, 6), 0.0, round(z, 6)]


def main() -> None:
    addr = os.environ.get("RIG_ADDR", "127.0.0.1:7700")
    module = os.environ.get("RIG_MODULE", "input-kbd")

    sock = connect_with_retry(addr)
    reader = sock.makefile("r", encoding="utf-8")

    send_msg(
        sock,
        {
            "op": "hello",
            "module": module,
            "version": "0.1.0",
            "sub": ["sys.key"],
        },
    )

    last_move = [0.0, 0.0, 0.0]
    send_msg(
        sock,
        {
            "op": "set",
            "entity": "input",
            "component": "std.input.axis.v1",
            "value": {"move": last_move, "turn": 0.0},
        },
    )

    pressed: set[str] = set()
    try:
        for line in reader:
            raw = line.strip()
            if not raw:
                continue
            try:
                msg = json.loads(raw)
            except json.JSONDecodeError:
                continue

            if msg.get("op") == "event" and msg.get("topic") == "sys.key":
                payload = msg.get("payload") or {}
                code = payload.get("code")
                if not isinstance(code, str):
                    continue
                if payload.get("down"):
                    pressed.add(code)
                else:
                    pressed.discard(code)

                move = compute_move(pressed)
                if move != last_move:
                    last_move = move
                    send_msg(
                        sock,
                        {
                            "op": "set",
                            "entity": "input",
                            "component": "std.input.axis.v1",
                            "value": {"move": move, "turn": 0.0},
                        },
                    )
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
