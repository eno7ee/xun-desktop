#!/usr/bin/env python3
"""手动验证 REALITY 全链路闭环：genconfig → import → 双内核 → SOCKS5 探针 → 数据往返 → 计数器。"""
import json, socket, subprocess, sys, threading, time, re, os
from probe_process import supervised

BIN = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "bin", "xun")
TMP = "/tmp/xrz-fixture"

def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    p = s.getsockname()[1]
    s.close()
    return p

def spawn_listener(port, echo=False):
    """fallback: accept 即挂住; echo: accept 后回显。"""
    srv = socket.socket()
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    srv.bind(("127.0.0.1", port))
    srv.listen(4)
    def loop():
        while True:
            try:
                conn, _ = srv.accept()
            except OSError:
                return
            if echo:
                conn.settimeout(3)
                try:
                    while True:
                        data = conn.recv(4096)
                        print(f"[echo] recv {len(data)} bytes: {data[:60]!r}", flush=True)
                        if not data:
                            break
                        conn.sendall(data)
                        print("[echo] sent back", flush=True)
                except OSError as e:
                    print(f"[echo] conn error/timeout: {e}", flush=True)
            # 非 echo（fallback）：连接保持直到对端关闭或 5s 挂底
            threading.Thread(target=lambda c=conn: (time.sleep(5), c.close()), daemon=True).start()
    threading.Thread(target=loop, daemon=True).start()
    return port

fallback_port = spawn_listener(0) if False else free_port()
spawn_listener(fallback_port, echo=False)
echo_port = spawn_listener(free_port(), echo=True)
server_port, client_socks, client_api, server_api = (free_port() for _ in range(4))
print(f"fallback={fallback_port} echo={echo_port} server={server_port} socks={client_socks} c_api={client_api} s_api={server_api}")

uuid = "b831381d-6324-4d53-ad4f-8cda48b30811"

# 1) genconfig → server.json + 分享链接（stdout 捕获 vless://）
r = subprocess.run([BIN, "genconfig", "--port", str(server_port), "--listen", "127.0.0.1",
                    "--uuid", uuid, "--dest", f"127.0.0.1:{fallback_port}",
                    "--server-names", "127.0.0.1", "--server-addr", "127.0.0.1",
                    "-o", f"{TMP}/server.json"], capture_output=True, text=True, timeout=15)
link = next((l.strip() for l in r.stdout.splitlines() if l.strip().startswith("vless://")), None)
assert link, f"no share link in stdout:\n{r.stdout}\n{r.stderr}"
print("share link ok")

# 2) import → client.json
r = subprocess.run([BIN, "import", "-o", f"{TMP}/client.json", "--socks-port", str(client_socks), link],
                   capture_output=True, text=True, timeout=15)
assert r.returncode == 0, f"import failed: {r.stderr}"
client = json.load(open(f"{TMP}/client.json"))
print("client.json keys:", sorted(client.keys()))
print("client inbounds:", json.dumps(client.get("inbounds"), indent=1)[:400])
print("client outbound tags:", [o.get("tag") for o in client.get("outbounds", [])])

# 3) 注入 api 段
client["api"] = {"listen": f"127.0.0.1:{client_api}", "token": "c-tok"}
client["shutdownGracePeriod"] = 5
server = json.load(open(f"{TMP}/server.json"))
server["api"] = {"listen": f"127.0.0.1:{server_api}", "token": "s-tok"}
server["shutdownGracePeriod"] = 5
# 测试专用：显式放行回环/私网目标（内核安全默认 block_private 会黑洞回环，
# 运维可用 finalRules 显式覆盖 —— 本测试用它验证完整 relay 链路）
for out in server["outbounds"]:
    if out["protocol"] == "freedom":
        out["settings"]["finalRules"] = [{"action": "allow"}]
json.dump(client, open(f"{TMP}/client.json", "w"), indent=1)
json.dump(server, open(f"{TMP}/server.json", "w"), indent=1)

# 4) 起双内核
def kernel(role):
    return supervised([BIN, "-c", f"{TMP}/{role}.json", "-l", "debug", "run"],
                      f"{TMP}/{role}.log")

with kernel("server"), kernel("client"):
    def wait_api(port, token, timeout=10):
        import urllib.request
        req = urllib.request.Request(f"http://127.0.0.1:{port}/readyz")
        req.add_header("Authorization", f"Bearer {token}")
        deadline = time.time() + timeout
        while time.time() < deadline:
            try:
                with urllib.request.urlopen(req, timeout=1) as resp:
                    if resp.status == 200:
                        return True
            except Exception:
                time.sleep(0.05)
        return False
    assert wait_api(server_api, "s-tok"), "server not ready: " + open(f"{TMP}/server.log").read()[-800:]
    assert wait_api(client_api, "c-tok"), "client not ready: " + open(f"{TMP}/client.log").read()[-800:]
    print("both kernels ready")

    # 5) SOCKS5 探针 + 数据往返
    s = socket.create_connection(("127.0.0.1", client_socks), timeout=8)
    s.sendall(b"\x05\x01\x00")
    assert s.recv(2) == b"\x05\x00", "handshake failed"
    s.sendall(b"\x05\x01\x00\x03\x09localhost" + struct.pack(">H", echo_port) if False else
              b"\x05\x01\x00\x01\x7f\x00\x00\x01" + (echo_port).to_bytes(2, "big"))
    reply = s.recv(64)
    print("connect reply:", reply.hex())
    assert reply[1] == 0, f"CONNECT failed REP={reply[1]}"
    s.sendall(b"hello-xun-v1")
    got = s.recv(1024)
    print("roundtrip:", got)
    assert got == b"hello-xun-v1", "data roundtrip mismatch"
    s.close()
    time.sleep(6)  # relay 无半关闭立即结束，idle 超时(5s)后才落账计数

    # 6) 计数器（两端都查）
    import urllib.request
    for label, port, tok in (("client", client_api, "c-tok"), ("server", server_api, "s-tok")):
        req = urllib.request.Request(f"http://127.0.0.1:{port}/stats/query?pattern=.*&reset=0")
        req.add_header("Authorization", f"Bearer {tok}")
        with urllib.request.urlopen(req, timeout=3) as resp:
            stats = json.load(resp)["stats"]
        print(f"{label} stats:", stats)
        assert any(e["value"] > 0 for e in stats), f"{label} counters all zero"
print("E2E OK")
