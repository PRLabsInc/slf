import hashlib
import hmac
import json
import os
import queue
import secrets
import shutil
import subprocess
import sys
import threading
import time
import urllib.request

REPLY = os.fdopen(os.dup(1), "w")
os.dup2(2, 1)

FILES = ("train/train.jsonl", "train/valid.jsonl", "test.jsonl")
MIN_EXAMPLES = 10
BATCH = 4
VAL_BATCHES = 10
TEMPLATE_ARGS = {"enable_thinking": False}
LAYERS = 16
PASSES = 2
MIN_STEPS = 60
PATIENCE_STEPS = 60
SERVE_WAIT = 600


class Stopped(Exception):
    pass


class Problem(Exception):
    pass


def say(obj):
    REPLY.write(json.dumps(obj) + "\n")
    REPLY.flush()


def canonical(obj):
    return json.dumps(obj, sort_keys=True, separators=(",", ":"), ensure_ascii=False)


def snapshot_hash(root):
    h = hashlib.sha256()
    for name in FILES:
        with open(os.path.join(root, name), "rb") as f:
            data = f.read()
        h.update(("%s %d\n" % (name, len(data))).encode())
        h.update(data)
    return h.hexdigest()


def place(seed, prompt):
    digest = hashlib.sha256(("%d\n%s" % (seed, canonical(prompt))).encode()).hexdigest()
    return int(digest[:16], 16) / float(1 << 64)


def check_example(ex):
    messages = ex.get("messages")
    if not isinstance(messages, list) or len(messages) < 2:
        raise Problem("Each example needs a question and an answer")
    for m in messages:
        if not isinstance(m, dict) or not isinstance(m.get("role"), str) or not isinstance(m.get("content"), str):
            raise Problem("Each message needs a role and text")
    last = messages[-1]
    if last["role"] != "assistant" or not last["content"].strip():
        raise Problem("Each example must end with the answer")
    return [{"role": m["role"], "content": m["content"]} for m in messages]


def split(examples, seed, test_share, valid_share):
    rows = []
    for ex in examples:
        messages = check_example(ex)
        rows.append((place(seed, messages[:-1]), canonical(messages), messages))
    rows.sort(key=lambda r: (r[0], r[1]))
    seen = set()
    unique = []
    for r in rows:
        if r[1] in seen:
            continue
        seen.add(r[1])
        unique.append(r)
    if len(unique) < MIN_EXAMPLES:
        raise Problem("Training needs at least %d different examples. This task has %d." % (MIN_EXAMPLES, len(unique)))
    test = [r for r in unique if r[0] < test_share]
    valid = [r for r in unique if test_share <= r[0] < test_share + valid_share]
    train = [r for r in unique if r[0] >= test_share + valid_share]
    if not test:
        test.append(train.pop(0) if train else valid.pop(0))
    if not valid:
        valid.append(train.pop(0))
    if not train:
        raise Problem("Too few examples are left to train on")
    return train, valid, test


def write_jsonl(path, rows):
    with open(path, "w", encoding="utf-8") as f:
        for r in rows:
            f.write(json.dumps({"messages": r[2]}, ensure_ascii=False, separators=(",", ":")) + "\n")


def prepare(job, ctx):
    root = job["dir"]
    seed = int(job.get("seed", 0))
    train, valid, test = split(job["examples"], seed, float(job.get("test_share", 0.2)), float(job.get("valid_share", 0.1)))
    os.makedirs(root, exist_ok=True)
    staging = os.path.join(root, ".staging-%d" % os.getpid())
    shutil.rmtree(staging, ignore_errors=True)
    os.makedirs(os.path.join(staging, "train"))
    write_jsonl(os.path.join(staging, FILES[0]), train)
    write_jsonl(os.path.join(staging, FILES[1]), valid)
    write_jsonl(os.path.join(staging, FILES[2]), test)
    digest = snapshot_hash(staging)
    final = os.path.join(root, digest)
    if os.path.isdir(final):
        shutil.rmtree(staging)
    else:
        os.rename(staging, final)
    return {"hash": digest, "dir": final, "train": len(train), "valid": len(valid), "test": len(test)}


def snapshot(job):
    root = job["data"]
    if snapshot_hash(root) != job["hash"]:
        raise Problem("The training data changed since it was prepared")
    return root


def count_lines(path):
    with open(path, encoding="utf-8") as f:
        return sum(1 for line in f if line.strip())


def local_model(job, ctx):
    from huggingface_hub import snapshot_download

    try:
        return snapshot_download(repo_id=job["base"], revision=job.get("revision"), local_files_only=True)
    except Exception:
        raise Problem("%s isn't on this Mac yet. Download it first." % job["base"])


def clear_partials(repo):
    from huggingface_hub import constants

    blobs = os.path.join(constants.HF_HUB_CACHE, "models--" + repo.replace("/", "--"), "blobs")
    try:
        names = os.listdir(blobs)
    except OSError:
        return
    for name in names:
        if name.endswith(".incomplete"):
            try:
                os.remove(os.path.join(blobs, name))
            except OSError:
                pass


def fetch(job, ctx):
    if not ctx.get("downloads"):
        raise Problem("Downloads are turned off for this engine")
    from huggingface_hub import HfApi, constants, hf_hub_download, snapshot_download

    info = HfApi().model_info(job["base"], revision=job.get("revision"), files_metadata=True)
    files = [(s.rfilename, s.size or 0) for s in info.siblings]
    total = sum(size for _, size in files)
    done = 0
    clear_partials(job["base"])
    blobs = os.path.join(constants.HF_HUB_CACHE, "models--" + job["base"].replace("/", "--"), "blobs")
    state = {"done": 0, "live": True}

    def partial():
        try:
            return sum(os.path.getsize(os.path.join(blobs, n)) for n in os.listdir(blobs) if n.endswith(".incomplete"))
        except OSError:
            return 0

    def tick():
        while state["live"]:
            time.sleep(1)
            if state["live"]:
                say({"event": "fetch", "done": min(total, state["done"] + partial()), "total": total})

    threading.Thread(target=tick, daemon=True).start()
    try:
        for name, size in files:
            if ctx["stop"].is_set():
                raise Stopped()
            hf_hub_download(job["base"], name, revision=info.sha)
            done += size
            state["done"] = done
            say({"event": "fetch", "done": done, "total": total})
    finally:
        state["live"] = False
    clear_partials(job["base"])
    path = snapshot_download(repo_id=job["base"], revision=info.sha, local_files_only=True)
    asked = job.get("revision")
    if asked and asked != info.sha:
        refs = os.path.join(os.path.dirname(os.path.dirname(path)), "refs")
        os.makedirs(refs, exist_ok=True)
        with open(os.path.join(refs, asked), "w") as f:
            f.write(info.sha)
    return {"path": path, "revision": info.sha}


def fitted_steps(asked, train_count, batch):
    return max(1, min(int(asked), max(MIN_STEPS, round(PASSES * train_count / max(1, batch)))))


def train_settings(job, train_count, valid_count, layer_count):
    asked_batch = int(job.get("batch_size") or BATCH)
    batch = max(1, min(asked_batch, train_count, valid_count))
    steps = fitted_steps(job["steps"], train_count, batch)
    grad_checkpoint = bool(job.get("grad_checkpoint", False))
    return {
        "model": job["model_path"],
        "train": True,
        "test": False,
        "data": job["data_train"],
        "fine_tune_type": "lora",
        "seed": int(job["seed"]),
        "iters": steps,
        "learning_rate": float(job["learning_rate"]),
        "lora_parameters": {"rank": int(job["rank"]), "dropout": 0.0, "scale": 20.0},
        "num_layers": min(LAYERS, layer_count),
        "batch_size": batch,
        "val_batches": min(VAL_BATCHES, max(1, (valid_count + batch - 1) // batch)),
        "steps_per_report": max(1, steps // 100),
        "steps_per_eval": max(15, steps // 6),
        "save_every": steps,
        "mask_prompt": True,
        "grad_checkpoint": grad_checkpoint,
        "max_seq_length": 1024,
        "adapter_path": job["adapter"],
        "resume_adapter_file": job.get("resume"),
        "report_to": None,
    }


def train(job, ctx):
    root = snapshot(job)
    steps = int(job["steps"])
    if steps < 1 or int(job["rank"]) < 1 or float(job["learning_rate"]) <= 0:
        raise Problem("Steps, rank and learning rate must be above zero")
    import types

    import mlx.core as mx
    import numpy as np
    from mlx_lm import lora
    from mlx_lm.tuner.callbacks import TrainingCallback
    from mlx_lm.tuner.datasets import load_dataset
    from mlx_lm.utils import load

    ctx["loaded"] = None
    path = local_model(job, ctx)
    model, tokenizer = load(path)
    train_count = count_lines(os.path.join(root, FILES[0]))
    valid_count = count_lines(os.path.join(root, FILES[1]))
    job = dict(job, model_path=path, data_train=os.path.join(root, "train"))
    settings = dict(lora.CONFIG_DEFAULTS)
    settings.update(train_settings(job, train_count, valid_count, len(model.layers)))
    args = types.SimpleNamespace(**settings)
    np.random.seed(args.seed)
    mx.random.seed(args.seed)
    train_set, valid_set, _ = load_dataset(args, tokenizer)
    steps = int(args.iters)
    last = {"loss": None, "valid_loss": None, "step": 0}
    best = {"loss": None, "base": None, "step": 0}
    best_file = os.path.join(job["adapter"], "best.safetensors")
    stop = ctx["stop"]

    class Enough(Exception):
        pass

    def keep_best(it, loss):
        from mlx.utils import tree_flatten

        if best["base"] is None:
            best["base"] = loss
            return
        if best["loss"] is None or loss < best["loss"]:
            best.update(loss=loss, step=it)
            os.makedirs(job["adapter"], exist_ok=True)
            mx.save_safetensors(best_file, dict(tree_flatten(model.trainable_parameters())))
            return
        if it - best["step"] >= max(PATIENCE_STEPS, steps // 4):
            raise Enough()

    class Report(TrainingCallback):
        def on_train_loss_report(self, info):
            last["step"] = int(info["iteration"])
            last["loss"] = float(info["train_loss"])
            say({"event": "progress", "step": last["step"], "steps": steps, "loss": last["loss"], "valid_loss": last["valid_loss"]})
            if stop.is_set():
                raise Stopped()

        def on_val_loss_report(self, info):
            it = int(info["iteration"])
            last["valid_loss"] = float(info["val_loss"])
            say({"event": "progress", "step": 0 if it <= 0 else min(steps, it + 1), "steps": steps, "loss": last["loss"], "valid_loss": last["valid_loss"]})
            if stop.is_set():
                raise Stopped()
            keep_best(it, last["valid_loss"])

    try:
        lora.train_model(args, model, train_set, valid_set, Report())
    except Enough:
        pass
    if os.path.exists(best_file):
        os.replace(best_file, os.path.join(job["adapter"], "adapters.safetensors"))
        try:
            model.load_weights(os.path.join(job["adapter"], "adapters.safetensors"), strict=False)
            ctx["loaded"] = (path, job["adapter"], model, tokenizer)
        except Exception:
            ctx["loaded"] = None
    else:
        ctx["loaded"] = (path, job["adapter"], model, tokenizer)
    say({"event": "progress", "step": steps, "steps": steps, "loss": last["loss"], "valid_loss": best["loss"]})
    return {"adapter": job["adapter"], "loss": last["loss"], "valid_loss": best["loss"] if best["loss"] is not None else last["valid_loss"], "base_valid_loss": best["base"], "best_step": best["step"], "steps": steps}


def evaluate(job, ctx):
    root = snapshot(job)
    from mlx_lm import generate
    from mlx_lm.sample_utils import make_logits_processors, make_sampler
    from mlx_lm.utils import load

    path = local_model(job, ctx)
    adapter = job.get("adapter")
    cached = ctx.get("loaded")
    if cached and cached[0] == path and cached[1] == adapter:
        model, tokenizer = cached[2], cached[3]
    else:
        ctx["loaded"] = None
        model, tokenizer = load(path, adapter_path=adapter)
        ctx["loaded"] = (path, adapter, model, tokenizer)
    sampler = make_sampler(temp=0.0)
    steady = make_logits_processors(repetition_penalty=1.15, repetition_context_size=64)
    with open(os.path.join(root, FILES[2]), encoding="utf-8") as f:
        rows = [json.loads(line) for line in f if line.strip()]
    if job.get("limit"):
        rows = rows[: int(job["limit"])]
    out = job["out"]
    os.makedirs(os.path.dirname(out), exist_ok=True)
    with open(out, "w", encoding="utf-8") as f:
        for i, row in enumerate(rows):
            if ctx["stop"].is_set():
                raise Stopped()
            messages = row["messages"]
            prompt = tokenizer.apply_chat_template(messages[:-1], add_generation_prompt=True, return_dict=False, **TEMPLATE_ARGS)
            text = generate(model, tokenizer, prompt=prompt, max_tokens=int(job.get("max_tokens", 512)), sampler=sampler, logits_processors=steady)
            f.write(json.dumps({"messages": messages[:-1], "expected": messages[-1]["content"], "answer": text}, ensure_ascii=False) + "\n")
            say({"event": "answer", "done": i + 1, "total": len(rows)})
    return {"answers": out, "count": len(rows)}


def wait_healthy(port, proc, seconds, stop):
    until = time.time() + seconds
    url = "http://127.0.0.1:%d/health" % port
    while time.time() < until:
        if stop.is_set():
            raise Stopped()
        if proc.poll() is not None:
            raise Problem("The model server stopped while starting")
        try:
            with urllib.request.urlopen(url, timeout=2) as r:
                if r.status == 200:
                    return
        except Exception:
            pass
        time.sleep(0.5)
    raise Problem("The model server didn't start in time")


TOKEN_ENV = "SLF_SERVER_TOKEN"


def locked_server(argv):
    token = os.environ.pop(TOKEN_ENV, "")
    if not token:
        raise SystemExit("No server token")
    from mlx_lm import server

    expected = ("Bearer " + token).encode()

    def allowed(handler):
        given = (handler.headers.get("Authorization") or "").encode()
        return hmac.compare_digest(given, expected)

    def guard(method, open_paths=()):
        def checked(self):
            if self.path in open_paths or allowed(self):
                return method(self)
            self.send_response(401)
            self.send_header("Content-type", "text/plain")
            self.end_headers()
            self.wfile.write(b"Unauthorized")

        return checked

    server.APIHandler.do_POST = guard(server.APIHandler.do_POST)
    server.APIHandler.do_GET = guard(server.APIHandler.do_GET, ("/health",))
    server.APIHandler.do_OPTIONS = guard(server.APIHandler.do_OPTIONS)
    sys.argv = ["mlx_lm.server"] + argv
    server.main()


def server_command(job, ctx):
    cmd = [
        sys.executable,
        "-I",
        os.path.abspath(__file__),
        "--locked-server",
        "--model",
        local_model(job, ctx),
        "--host",
        "127.0.0.1",
        "--port",
        str(int(job["port"])),
        "--prompt-cache-size",
        "4",
        "--prompt-cache-bytes",
        "1536MB",
        "--chat-template-args",
        json.dumps(TEMPLATE_ARGS),
    ]
    if job.get("adapter"):
        cmd += ["--adapter-path", job["adapter"]]
    if job.get("draft_base"):
        draft = local_model({"base": job["draft_base"], "revision": job.get("draft_revision")}, ctx)
        cmd += ["--draft-model", draft, "--num-draft-tokens", "4"]
    return cmd


def serve(job, ctx):
    ctx["loaded"] = None
    stop_server(ctx)
    port = int(job["port"])
    log = subprocess.DEVNULL
    if job.get("log"):
        os.makedirs(os.path.dirname(job["log"]), exist_ok=True)
        log = open(job["log"], "ab")
    token = secrets.token_urlsafe(32)
    env = dict(os.environ, HF_HUB_OFFLINE="1")
    env[TOKEN_ENV] = token
    proc = subprocess.Popen(ctx["server_command"](job, ctx), stdin=subprocess.DEVNULL, stdout=log, stderr=log, env=env)
    ctx["server"] = proc
    try:
        wait_healthy(port, proc, float(job.get("wait", SERVE_WAIT)), ctx["stop"])
    except Problem as e:
        stop_server(ctx)
        last = ""
        try:
            with open(job["log"], "rb") as f:
                lines = [l.strip() for l in f.read()[-4000:].decode("utf-8", "replace").splitlines() if l.strip()]
                last = lines[-1][:200] if lines else ""
        except Exception:
            pass
        raise Problem("%s: %s" % (e, last) if last else str(e))
    except Exception:
        stop_server(ctx)
        raise
    return {"url": "http://127.0.0.1:%d/v1" % port, "model": "default_model", "plain": local_model(job, ctx) if job.get("adapter") else "default_model", "pid": proc.pid, "token": token}


def stop_server(ctx):
    proc = ctx.get("server")
    ctx["server"] = None
    if proc is None or proc.poll() is not None:
        return
    proc.terminate()
    try:
        proc.wait(timeout=10)
    except subprocess.TimeoutExpired:
        proc.kill()
        proc.wait()


def _prepare_wav(audio_path):
    ext = os.path.splitext(audio_path)[1].lower()
    if ext == ".wav":
        return audio_path, None
    afconvert = shutil.which("afconvert") or ("/usr/bin/afconvert" if os.path.isfile("/usr/bin/afconvert") else None)
    if not afconvert:
        return audio_path, None
    import tempfile

    fd, tmp_wav = tempfile.mkstemp(prefix="slf-asr-", suffix=".wav")
    os.close(fd)
    proc = subprocess.run(
        [afconvert, "-f", "WAVE", "-d", "LEI16@16000", "-c", "1", audio_path, tmp_wav],
        stdout=subprocess.DEVNULL,
        stderr=subprocess.PIPE,
    )
    if proc.returncode != 0:
        try:
            os.remove(tmp_wav)
        except OSError:
            pass
        return audio_path, None
    return tmp_wav, tmp_wav


def _load_asr(model_id, hf_fallback, ctx):
    cached = ctx.get("asr")
    if cached and cached[0] in (model_id, hf_fallback):
        return cached
    ctx["asr"] = None
    try:
        from mlx_audio.stt import load as mlx_stt_load

        model = mlx_stt_load(model_id)
        entry = (model_id, "mlx-audio", model, None)
    except ImportError:
        from transformers import AutoModelForSpeechSeq2Seq, AutoProcessor

        processor = AutoProcessor.from_pretrained(hf_fallback)
        model = AutoModelForSpeechSeq2Seq.from_pretrained(hf_fallback, device_map="auto")
        entry = (hf_fallback, "transformers", model, processor)
    ctx["asr"] = entry
    return entry


def warmup_asr(job, ctx):
    model_id = job.get("model") or "mlx-community/cohere-transcribe-2.0-nano-bf16"
    hf_fallback = job.get("hf_fallback") or "CohereLabs/cohere-transcribe-2.0-nano"
    active_id, backend, _, _ = _load_asr(model_id, hf_fallback, ctx)
    return {"model": active_id, "backend": backend}


def transcribe(job, ctx):
    audio_path = job.get("audio") or ""
    if not audio_path or not os.path.isfile(audio_path):
        raise Problem("Audio file not found: %s" % audio_path)
    model_id = job.get("model") or "mlx-community/cohere-transcribe-2.0-nano-bf16"
    hf_fallback = job.get("hf_fallback") or "CohereLabs/cohere-transcribe-2.0-nano"
    language = job.get("language") or "auto"
    mode = job.get("transcript_mode") or "clean"

    wav_path, cleanup = _prepare_wav(audio_path)
    try:
        active_id, backend, model, processor = _load_asr(model_id, hf_fallback, ctx)

        if backend == "mlx-audio":
            res = model.generate(wav_path, language=language, transcript_mode=mode)
            text = res.text if hasattr(res, "text") else str(res)
        else:
            inputs = processor.apply_transcription_request(
                wav_path,
                language=language,
                transcript_mode=mode,
            ).to(model.device, dtype=model.dtype)
            outputs = model.generate(**inputs)
            decoded = processor.decode(
                outputs,
                skip_special_tokens=True,
                audio_chunk_index=inputs.get("audio_chunk_index"),
            )
            text = decoded[0] if isinstance(decoded, list) and decoded else str(decoded)

        return {"text": text.strip(), "model": active_id, "backend": backend}
    finally:
        if cleanup:
            try:
                os.remove(cleanup)
            except OSError:
                pass


JOBS = {"prepare": prepare, "fetch": fetch, "train": train, "evaluate": evaluate, "serve": serve, "transcribe": transcribe, "warmup_asr": warmup_asr}


def reader(jobs, stop):
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            job = json.loads(line)
        except ValueError:
            say({"ok": False, "error": "That line wasn't JSON"})
            continue
        if job.get("job") == "stop":
            stop.set()
        jobs.put(job)
    stop.set()
    jobs.put(None)


def version():
    try:
        from importlib.metadata import version as v

        return v("mlx-lm")
    except Exception:
        return ""


def leave_with_parent(ctx, parent):
    while True:
        time.sleep(2)
        if os.getppid() != parent:
            try:
                stop_server(ctx)
            finally:
                os._exit(0)


def main(jobs_table=None, engine=None, server_command_fn=None):
    table = dict(JOBS)
    table.update(jobs_table or {})
    stop = threading.Event()
    ctx = {"stop": stop, "server": None, "downloads": os.environ.get("HF_HUB_OFFLINE") == "0", "server_command": server_command_fn or server_command}
    jobs = queue.Queue()
    threading.Thread(target=reader, args=(jobs, stop), daemon=True).start()
    threading.Thread(target=leave_with_parent, args=(ctx, os.getppid()), daemon=True).start()
    say({"ready": True, "engine": engine or "mlx-lm", "version": version() if engine is None else engine})
    try:
        while True:
            job = jobs.get()
            if job is None:
                break
            name = job.get("job")
            if name == "stop":
                stop_server(ctx)
                say({"ok": True, "job": "stop"})
                break
            handler = table.get(name)
            if handler is None:
                say({"ok": False, "job": name, "error": "Unknown job: %s" % name})
                continue
            try:
                result = handler(job, ctx)
                reply = {"ok": True, "job": name}
                reply.update(result)
                say(reply)
            except Stopped:
                say({"ok": False, "job": name, "stopped": True, "error": "Stopped"})
            except Problem as e:
                say({"ok": False, "job": name, "error": str(e)})
            except Exception as e:
                say({"ok": False, "job": name, "error": "%s: %s" % (type(e).__name__, e)})
    finally:
        stop_server(ctx)


if __name__ == "__main__":
    if len(sys.argv) > 1 and sys.argv[1] == "--locked-server":
        locked_server(sys.argv[2:])
    else:
        main()
