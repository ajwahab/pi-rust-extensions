#!/usr/bin/env python3
"""Interleave Linux release builds. Run from the repo root with PI_BIN set.

Pass directories containing pi-rust-ext and (for split builds) pi-rust-ext-extra.
Outputs one JSON row per measured batch. us is wall time per call. cpu_us
sums extension thread runtimes per call. kib is the extension's peak RSS
or, 150 ms after first state, the sum of child RSS (shared pages counted per process).
Startup also reports proportional and anonymous memory in KiB.

Reproduce with Rust 1.98.1 and the Linux tool versions in docs/release.md.
In separate checkouts of aae4bbf, de19485, 8646073 and the candidate, run

    export XDG_CACHE_HOME="$PWD/target/cache"
    cargo zigbuild --release --locked -p pi-rust-ext --bins --target aarch64-unknown-linux-musl

Also rebuild aae4bbf with CARGO_PROFILE_RELEASE_OPT_LEVEL=s in its own
target directory. From the candidate root, with the release directories
below pointing to the corresponding target/aarch64-unknown-linux-musl/release

    python3 scripts/fetch-ci-pi.py --dest target/host
    export PI_BIN="$PWD/target/host/pi"
    python3 scripts/bench-runtime.py --runtime 0 old base new
    python3 scripts/bench-runtime.py --startup 0 --runtime 72 old size base new
    taskset -c 8 python3 scripts/bench-runtime.py --startup 0 --runtime 60 old size trim base new

For archive sizes, stage each binary with that revision's LICENSE and README.md.
Run tar -C "$stage" --mtime=@0 -czf "$binary.tar.gz" "$binary" LICENSE README.md.
"""
import argparse
import json
import os
import random
import subprocess
import tempfile
from contextlib import ExitStack, contextmanager
from pathlib import Path
from time import perf_counter_ns, sleep

CATALOG = json.loads(Path("marketplace.json").read_text())["extensions"]
BINARY = {e["name"]: e.get("binary", "pi-rust-ext") for e in CATALOG}
MANY = """todo goal rewind ssh iterm2 statusline ask-user-question subagents
claude-marketplace context-include deferred compact-tui workflows plan-mode
background-tasks tool-results hooks permissions timers recap web-search typesafe""".split()
TERMINAL = "".join(
    f"\x1b[32mPASS\x1b[0m src/module_{i:04}.rs  tests::case_{i:04} ... ok   \r\n"
    for i in range(1000)
)


def line(obj):
    return (json.dumps(obj, separators=(",", ":")) + "\n").encode()


def binary(build, name):
    return build / (BINARY[name] if (build / "pi-rust-ext-extra").exists() else "pi-rust-ext")


@contextmanager
def fixture():
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        agent = root / "agent"
        agent.mkdir()
        env = dict(HOME=tmp, PI_CODING_AGENT_DIR=str(agent), PATH="/usr/bin:/bin",
                   PI_OFFLINE="1", PI_SKIP_VERSION_CHECK="1", LANG="C")
        yield root, env


def rpc(method, **params):
    return line(dict(jsonrpc="2.0", id=1, method=method, params=params))


def exchange(proc, request):
    proc.stdin.write(request)
    proc.stdin.flush()
    while True:
        data = json.loads(proc.stdout.readline())
        if "method" not in data:
            if "error" in data:
                raise RuntimeError(data)
            return data["result"]
        if data["method"] not in ("session.appendEntry", "events.subscribe", "session.getBranch"):
            raise RuntimeError(data)
        result = [] if data["method"] == "session.getBranch" else None
        proc.stdin.write(line(dict(jsonrpc="2.0", id=data["id"], result=result)))
        proc.stdin.flush()


def memory(pid, name):
    for field in Path(f"/proc/{pid}/status").read_text().splitlines():
        if field.startswith(name + ":"):
            return int(field.split()[1])
    raise RuntimeError(name)


@contextmanager
def runtime(build, name):
    with fixture() as (root, env), subprocess.Popen(
        [binary(build, name), name], cwd=root, env=env,
        stdin=subprocess.PIPE, stdout=subprocess.PIPE,
    ) as proc:
        ctx = dict(cwd=str(root), mode="rpc", hasUI=False, sessionId="bench")
        exchange(proc, rpc("initialize", **ctx, protocolVersion=1, piVersion="0.9.2",
                           agentDir=env["PI_CODING_AGENT_DIR"], platform="linux"))
        proc.stdin.write(line(dict(jsonrpc="2.0", method="initialized", params={})))
        exchange(proc, rpc("event", name="session_start", event=dict(type="session_start"), ctx=ctx))
        if name == "todo":
            tasks = [dict(subject=f"Write test {i}") for i in range(1, 11)]
            exchange(proc, rpc("tool.execute", name=name, ctx=ctx, toolCallId="seed",
                               params=dict(action="create", tasks=tasks)))
            request = rpc("tool.execute", name=name, ctx=ctx, toolCallId="list",
                          params=dict(action="list"))
            if len(exchange(proc, request)["details"]["tasks"]) != 10:
                raise RuntimeError("missing tasks")
        else:
            event = dict(type="tool_result", toolName="bash", toolCallId="test",
                         content=[dict(type="text", text=TERMINAL)], input={}, isError=False)
            request = rpc("event", name="tool_result", event=event, ctx=ctx)
            if "toolResults" not in exchange(proc, request)["patch"]["details"]:
                raise RuntimeError("missing stored result")
        proc.stdin.write(request)
        proc.stdin.flush()
        expected = proc.stdout.readline()
        if "result" not in json.loads(expected):
            raise RuntimeError(expected)
        yield proc, request, expected, root
        proc.stdin.close()
        if proc.wait(timeout=10):
            raise RuntimeError(proc.returncode)


def cpu_ns(pid):
    return sum(int(f.read_text().split()[0]) for f in Path(f"/proc/{pid}/task").glob("*/schedstat"))


def batch(worker, count):
    proc, request, expected, _ = worker
    cpu = cpu_ns(proc.pid)
    start = perf_counter_ns()
    for _ in range(count):
        proc.stdin.write(request)
        proc.stdin.flush()
        if proc.stdout.readline() != expected:
            raise RuntimeError("reply changed")
    elapsed = perf_counter_ns() - start
    used = cpu_ns(proc.pid) - cpu
    return dict(us=elapsed / (1000 * count), kib=memory(proc.pid, "VmHWM"),
                cpu_us=used / (1000 * count))


def launch(build, names):
    with fixture() as (root, env):
        pkg = root / "pkg"
        pkg.mkdir()
        native = [dict(command=str(binary(build, n)), args=[n]) for n in names]
        (pkg / "package.json").write_bytes(line(dict(name="bench", pi=dict(native=native))))
        provider = dict(baseUrl="http://127.0.0.1:1", api="openai-completions", apiKey="e2e-key",
                        models=[dict(id="mock-model", contextWindow=100000, maxTokens=4000)])
        (root / "agent/models.json").write_bytes(line(dict(providers=dict(mock=provider))))
        settings = dict(packages=[str(pkg)], defaultProvider="mock", defaultModel="mock-model")
        (root / "agent/settings.json").write_bytes(line(settings))
        cmd = [os.environ["PI_BIN"], "--mode", "rpc", "--no-session"]
        request = line(dict(type="get_state", id="state"))
        start = perf_counter_ns()
        with subprocess.Popen(cmd, cwd=root, env=env, stdin=subprocess.PIPE,
                              stdout=subprocess.PIPE) as proc:
            proc.stdin.write(request)
            proc.stdin.flush()
            while True:
                reply = json.loads(proc.stdout.readline())
                if reply.get("id") == "state":
                    break
            elapsed = (perf_counter_ns() - start) / 1000
            if not reply.get("success"):
                raise RuntimeError(reply)
            # Pi can still be reaping discovery processes when it answers get_state.
            sleep(0.15)
            children = {}
            for task in Path(f"/proc/{proc.pid}/task").glob("*/children"):
                for pid in task.read_text().split():
                    try:
                        cmdline = Path(f"/proc/{pid}/cmdline").read_bytes()
                    except FileNotFoundError:
                        # The child exited between the two procfs reads.
                        continue
                    if cmdline:
                        children[pid] = cmdline
            expected = [os.fsencode(binary(build, n)) + b"\0" + n.encode() + b"\0" for n in names]
            if sorted(children.values()) != sorted(expected):
                raise RuntimeError(f"unexpected live children {children}")
            rss = sum(memory(pid, "VmRSS") for pid in children)
            pss = anon = 0
            for pid in children:
                for field in Path(f"/proc/{pid}/smaps_rollup").read_text().splitlines():
                    if field.startswith("Pss:"):
                        pss += int(field.split()[1])
                    elif field.startswith("Anonymous:"):
                        anon += int(field.split()[1])
            proc.communicate(timeout=10)
            if proc.returncode:
                raise RuntimeError(proc.returncode)
            return dict(us=elapsed, kib=rss, pss_kib=pss, anon_kib=anon)


def compare(builds, label, rounds, measure):
    rng = random.Random(94)
    for i in range(-3, rounds):
        for build in rng.sample(builds, len(builds)):
            metrics = measure(build)
            if i >= 0:
                print(json.dumps(dict(build=str(build), case=label, batch=i, **metrics)),
                      flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("builds", type=Path, nargs="+")
    parser.add_argument("--startup", type=int, default=60)
    parser.add_argument("--runtime", type=int, default=36)
    args = parser.parse_args()
    builds = [b.resolve() for b in args.builds]
    if args.runtime:
        for name, count in [("todo", 400), ("tool-results", 5)]:
            with ExitStack() as stack:
                workers = {b: stack.enter_context(runtime(b, name)) for b in builds}
                if len({w[2] for w in workers.values()}) != 1:
                    raise RuntimeError("different replies across builds")
                compare(builds, name, args.runtime, lambda b: batch(workers[b], count))
                if name == "tool-results":
                    paths = [w[3] / "agent/ext/tool-results" for w in workers.values()]
                    stored, = paths[0].glob("store/*.txt")
                    for rel in ["stats.json", stored.relative_to(paths[0])]:
                        if len({(p / rel).read_bytes() for p in paths}) != 1:
                            raise RuntimeError(f"different {rel}")
    if args.startup:
        for names in [["todo"], MANY]:
            compare(builds, f"start-{len(names)}", args.startup, lambda b: launch(b, names))


if __name__ == "__main__":
    main()
