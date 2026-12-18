import json
import os
import sys
import time

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "..", "tools"))

import train_server as real

HTTP = r'''
import json, sys
from http.server import BaseHTTPRequestHandler, HTTPServer

class H(BaseHTTPRequestHandler):
    def log_message(self, *a):
        pass

    def send(self, body):
        data = json.dumps(body).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        if self.path == "/health":
            self.send({"status": "ok"})
        else:
            self.send({"object": "list", "data": [{"id": "default_model"}]})

    def do_POST(self):
        n = int(self.headers.get("Content-Length", 0))
        body = json.loads(self.rfile.read(n) or b"{}")
        last = body.get("messages", [{}])[-1].get("content", "")
        self.send({"object": "chat.completion", "model": body.get("model"), "choices": [{"index": 0, "message": {"role": "assistant", "content": "Fake answer: " + last}, "finish_reason": "stop"}]})

HTTPServer(("127.0.0.1", int(sys.argv[1])), H).serve_forever()
'''


def delay():
    ms = int(os.environ.get("SLF_FAKE_STEP_MS", "0"))
    if ms:
        time.sleep(ms / 1000.0)


def fetch(job, ctx):
    if not ctx.get("downloads"):
        raise real.Problem("Downloads are turned off for this engine")
    total = 3000
    for done in (1000, 2000, 3000):
        real.say({"event": "fetch", "done": done, "total": total})
    return {"path": "/fake/models/" + job["base"], "revision": job.get("revision") or "fake"}


def train(job, ctx):
    root = real.snapshot(job)
    steps = int(job["steps"])
    if steps < 1 or int(job["rank"]) < 1 or float(job["learning_rate"]) <= 0:
        raise real.Problem("Steps, rank and learning rate must be above zero")
    counts = (real.count_lines(os.path.join(root, real.FILES[0])), real.count_lines(os.path.join(root, real.FILES[1])))
    settings = real.train_settings(dict(job, model_path="/fake/models/" + job["base"], data_train=os.path.join(root, "train")), counts[0], counts[1], 28)
    report, check = settings["steps_per_report"], settings["steps_per_eval"]
    loss, valid = None, round(3.0 - int(job["seed"]) * 0.001, 4)
    real.say({"event": "progress", "step": 0, "steps": steps, "loss": None, "valid_loss": valid})
    for step in range(1, steps + 1):
        delay()
        if step % report == 0 or step == steps:
            loss = round(2.0 * (0.97 ** step), 4)
            real.say({"event": "progress", "step": step, "steps": steps, "loss": loss, "valid_loss": valid})
            if ctx["stop"].is_set():
                raise real.Stopped()
        if step % check == 0 or step == steps:
            valid = round(2.2 * (0.98 ** step), 4)
            real.say({"event": "progress", "step": step, "steps": steps, "loss": loss, "valid_loss": valid})
    os.makedirs(job["adapter"], exist_ok=True)
    with open(os.path.join(job["adapter"], "adapters.safetensors"), "wb") as f:
        f.write(b"fake adapter")
    with open(os.path.join(job["adapter"], "adapter_config.json"), "w") as f:
        json.dump(settings, f, sort_keys=True)
    return {"adapter": job["adapter"], "loss": loss, "valid_loss": valid, "steps": steps}


def evaluate(job, ctx):
    root = real.snapshot(job)
    with open(os.path.join(root, real.FILES[2]), encoding="utf-8") as f:
        rows = [json.loads(line) for line in f if line.strip()]
    if job.get("limit"):
        rows = rows[: int(job["limit"])]
    tag = "adapter" if job.get("adapter") else "base"
    out = job["out"]
    os.makedirs(os.path.dirname(out), exist_ok=True)
    with open(out, "w", encoding="utf-8") as f:
        for i, row in enumerate(rows):
            messages = row["messages"]
            answer = "%s says: %s" % (tag, messages[-2]["content"])
            f.write(json.dumps({"messages": messages[:-1], "expected": messages[-1]["content"], "answer": answer}, ensure_ascii=False) + "\n")
            real.say({"event": "answer", "done": i + 1, "total": len(rows)})
    return {"answers": out, "count": len(rows)}


HANG = "import os, sys, time\nopen(sys.argv[1], 'w').write(str(os.getpid()))\ntime.sleep(600)\n"


def server_command(job, ctx):
    hang = os.environ.get("SLF_FAKE_HANG_PID")
    if hang:
        return [sys.executable, "-c", HANG, hang]
    return [sys.executable, "-c", HTTP, str(int(job["port"]))]


if __name__ == "__main__":
    real.main({"fetch": fetch, "train": train, "evaluate": evaluate}, engine="fake", server_command_fn=server_command)
