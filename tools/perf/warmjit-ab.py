#!/usr/bin/env python3
"""Warm vs cold translation A/B on a test machine (first contact and first ragdoll).

  warmjit-ab.py record BIN OUTDIR SCRIPT FRAMES      (see record())
  warmjit-ab.py ROUNDS SCRIPT BIN [NAME=KIND[,VAR=val...] ...]     SCRIPT: fight | kill

Each round runs every variant, in order, one at a time in one of the box's game slots (WJ_TIMING_LOCK=1: the timing lock instead; WJ_CWD, WJ_CPUS
let two drivers run side by side). KIND is the
player's list the run starts with: none (cold), self (what a full earlier run of the same script
saved: the upper bound) or menu (a run that quit before the fight). VAR=val is added to that run's
environment (RS3_JIT_SEED=0 or =<seed.gz>). Prime runs are always cold and seedless. One JSON line
per run on stdout and in wj/result-SCRIPT.jsonl under the home folder. The trace is RS3_FRAME_TRACE (per frame:
blocks, translate_ms, pre_blocks, pre_ms (the list's share, cumulative), ms).
"""
import json, os, shutil, statistics, subprocess, sys, time, fcntl, glob

_HOME_DIR = os.path.expanduser("~")
HOME = os.path.join(_HOME_DIR, "bench")
CWD = os.path.expanduser(os.environ.get("WJ_CWD", os.path.join(_HOME_DIR, "rs3-perf-warmjit")))  # holds .run/ (data, overlays)
CPUS = os.environ.get("WJ_CPUS", "0,10")  # the game thread is pinned to the last, the rest to the first
W = os.path.join(_HOME_DIR, "wj")
GAME = os.path.join(_HOME_DIR, "rs3", "game")
SCRIPTS = {"fight": ("fight.txt", 4890, 7500), "kill": ("kill.txt", 4890, 9500)}
MENU_QUIT = 4850


class Slot:
    """One of the box's 3 game slots (game1..3.lock in the bench folder (`HOME`), as the box's game-slot
    wrapper takes them), or the timing lock .bench.lock in the bench folder (`HOME`) when
    WJ_TIMING_LOCK=1 (one run at a time)."""

    def __enter__(self):
        while True:
            names = [".bench.lock"] if os.environ.get("WJ_TIMING_LOCK") == "1" else [f"game{i}.lock" for i in (1, 2, 3)]
            for n in names:
                f = open(os.path.join(HOME, n), "w")
                try:
                    fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
                    self.f = f
                    return self
                except OSError:
                    f.close()
            time.sleep(5)

    def __exit__(self, *a):
        self.f.close()


def data_dir(name, cache_from=None):
    d = os.path.join(W, "data-" + name)
    shutil.rmtree(d, ignore_errors=True)
    os.makedirs(d)
    for x in ("mods", "mod-profiles"):
        os.symlink(os.path.join(HOME, "data-ab", x), os.path.join(d, x))
    if cache_from:
        shutil.copytree(cache_from, os.path.join(d, "cache"))
    return d


def run(binary, script, frames, dname, cache_from, trace, extra_env):
    shutil.rmtree(os.path.join(CWD, ".run/data"), ignore_errors=True)
    shutil.rmtree(os.path.join(CWD, ".run/overlays"), ignore_errors=True)
    ov = os.path.join(CWD, ".run/overlays/ab-new")
    os.makedirs(ov)
    subprocess.run(["cp", "-r", os.path.join(HOME, "emb-seed/Save"), ov])
    d = data_dir(f"{dname}-{os.getpid()}", None)
    cache = os.path.join(CWD, ".run/data/cache")  # headless runs keep the list here
    if cache_from:
        shutil.copytree(cache_from, cache)
    env = dict(os.environ, RS3_GAME_DIR=GAME, RS3_SKIP_MOVIES="startup", RS3_DATA_DIR=d,
               RS3_FRAME_TRACE=trace, RS3_EXEC="jit")  # native execution has no list to compare or record
    env.update(extra_env)
    args = ["taskset", "-c", CPUS, binary, "play", "--headless", "--window", "1920x1080", "--no-audio",
            "--script", script, "--frames", str(frames), "--renderer", "wgpu", "--profile", "ab-new"]
    log = open(trace + ".log", "w")
    t0 = time.time()
    p = subprocess.Popen(args, cwd=CWD, env=env, stdout=log, stderr=log)
    time.sleep(3)
    first, last = CPUS.split(",")
    for t in os.listdir(f"/proc/{p.pid}/task"):
        subprocess.run(["taskset", "-pc", first, t], capture_output=True)
    subprocess.run(["taskset", "-pc", last, str(p.pid)], capture_output=True)
    p.wait()
    return cache, time.time() - t0


def load(trace):
    out = []
    for l in open(trace):
        try:
            out.append(json.loads(l))
        except ValueError:
            pass
    return out


def pct(v, q):
    v = sorted(v)
    return v[min(len(v) - 1, int(len(v) * q))] if v else 0


def split_pre(fr):
    """Per frame: demand blocks / ms = the frame's translation minus the list's slice (cumulative
    pre_blocks / pre_ms in the trace; absent without a list)."""
    pb, pm = 0, 0.0
    for f in fr:
        b, m = f.get("pre_blocks", pb), f.get("pre_ms", pm)
        f["pre_b"], f["pre_m"] = b - pb, m - pm
        f["blocks"] = max(0, f["blocks"] - f["pre_b"])
        f["translate_ms"] = max(0.0, f["translate_ms"] - f["pre_m"])
        pb, pm = b, m
    return fr


def summarize(fr, f0, f1):
    fr = split_pre(fr)
    pre_ms = sum(f["pre_m"] for f in fr if f["frame"] <= f1)
    pre_blocks = sum(f["pre_b"] for f in fr if f["frame"] <= f1)
    pre_in = sum(f["pre_m"] for f in fr if f0 <= f["frame"] <= f1)
    w = [f for f in fr if f0 <= f["frame"] <= f1]
    ms = [f["ms"] for f in w]
    # the first 600 frames of the fight (first contact)
    c = [f for f in w if f["frame"] <= f0 + 600]
    return dict(
        pre_blocks=pre_blocks, pre_ms=round(pre_ms), pre_ms_in_window=round(pre_in, 1),
        frames=len(w), blocks=sum(f["blocks"] for f in w), translate_ms=round(sum(f["translate_ms"] for f in w), 1),
        contact_blocks=sum(f["blocks"] for f in c), contact_translate_ms=round(sum(f["translate_ms"] for f in c), 1),
        contact_max_ms=round(max((f["ms"] for f in c), default=0), 1),
        p50=round(pct(ms, .5), 1), p95=round(pct(ms, .95), 1), p99=round(pct(ms, .99), 1), max=round(max(ms, default=0), 1),
        over50=sum(1 for x in ms if x > 50), over100=sum(1 for x in ms if x > 100),
        over50_ms=round(sum(x for x in ms if x > 50), 0),
        mean=round(statistics.mean(ms), 2) if ms else 0)


def record(binary, outdir, sname, frames):
    """warmjit-ab.py record BIN OUTDIR SCRIPT FRAMES: one cold, seedless run; its list is copied to
    OUTDIR/SCRIPT-FRAMES.txt (an input of jit-seed-merge.py). The modules the run loaded
    (RS3_JIT_MODULES) go to OUTDIR/modules.txt, the first run's kept."""
    sfile, _, _ = SCRIPTS[sname]
    script = os.path.join(os.path.dirname(os.path.abspath(__file__)), sfile)
    os.makedirs(W, exist_ok=True)
    os.makedirs(outdir, exist_ok=True)
    with Slot():
        mods = os.path.join(outdir, f"modules-{sname}-{frames}.txt")
        cache, wall = run(binary, script, int(frames), "record", None, os.path.join(W, f"record-{sname}.jsonl"),
                          {"RS3_JIT_SEED": "0", "RS3_JIT_MODULES": mods})
        (f,) = glob.glob(cache + "/jit-*.txt")
        shutil.copy(f, os.path.join(outdir, f"{sname}-{frames}.txt"))
        if not os.path.exists(os.path.join(outdir, "modules.txt")):
            shutil.copy(mods, os.path.join(outdir, "modules.txt"))
    print("recorded", sname, frames, f"{wall:.0f}s", flush=True)


def main():
    if sys.argv[1] == "record":
        return record(*sys.argv[2:6])
    rounds, sname, binary = int(sys.argv[1]), sys.argv[2], sys.argv[3]
    specs = []  # (name, cache kind, env)
    for v in sys.argv[4:] or ["cold=none,RS3_JIT_SEED=0", "warm-self=self,RS3_JIT_SEED=0", "warm-menu=menu,RS3_JIT_SEED=0"]:
        name, rest = v.split("=", 1)
        kind, *kvs = rest.split(",")
        specs.append((name, kind, dict(kv.split("=", 1) for kv in kvs)))
    sfile, f0, f1 = SCRIPTS[sname]
    script = os.path.join(os.path.dirname(os.path.abspath(__file__)), sfile)
    os.makedirs(W, exist_ok=True)
    # Prime (cold, no seed): kind `self` needs a full run, `menu` a run that quits before the fight.
    primed = {"none": None}
    for kind, frames in (("self", f1 + 100), ("menu", MENU_QUIT)):
        if any(k == kind for _, k, _ in specs):
            with Slot():
                d, _ = run(binary, script, frames, "prime", None, os.path.join(W, f"prime-{sname}-{kind}.jsonl"),
                           {"RS3_JIT_SEED": "0"})
                c = os.path.join(W, f"cache-{sname}-{kind}")
                shutil.rmtree(c, ignore_errors=True)
                shutil.copytree(d, c)  # inside the slot: the next run wipes .run/data
            print("primed", kind, glob.glob(c + "/*"), flush=True)
    outf = open(os.path.join(W, f"result-{sname}.jsonl"), "a")
    r0 = int(os.environ.get("WJ_ROUND0", "0"))  # number rounds from r0 + 1 (to add rounds to an earlier log)
    for r in range(r0 + 1, r0 + rounds + 1):
        for name, kind, env in specs:
            with Slot():
                tr = os.path.join(W, f"{sname}-{name}-{r}.jsonl")
                _, wall = run(binary, script, f1 + 100, "run", primed[kind], tr, env)
            s = summarize(load(tr), f0, f1)
            s.update(variant=name, round=r, script=sname, wall_s=round(wall))
            print(json.dumps(s), flush=True)
            outf.write(json.dumps(s) + "\n")
            outf.flush()
    print("FIN", flush=True)


main()
