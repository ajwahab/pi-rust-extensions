# Benchmarks

Created 2026-12-24.

## Agent sessions

[pi-agent-bench](https://github.com/yannelli/pi-agent-bench) is the standard benchmark for these extensions. It runs real Pi RPC sessions against a loopback provider that replays fixed OpenAI and Anthropic streams. It compares builds in nested tiers: no extensions, the 5 most common features, 10, 15 and all 32. Its methodology and research are in that repository.

Compare a change with its base on Linux:

```bash
git clone https://github.com/yannelli/pi-agent-bench ../pi-agent-bench
cd ../pi-agent-bench
python3 -m pi_agent_bench fetch-pi target/pi
# Build both revisions with `cargo build --release --locked -p pi-rust-ext --bins`, then:
python3 -m pi_agent_bench stage ../pi-rust-extensions-base builds/base
python3 -m pi_agent_bench stage ../pi-rust-extensions builds/change
mkdir -p results
python3 -m pi_agent_bench run --pi target/pi/pi builds/base builds/change > results/run.jsonl
python3 -m pi_agent_bench report results/run.jsonl --baseline base --fail-on-regression
```

Use `--tiers solo` to measure each extension alone. A change that slows any tier needs a fix before it ships.

The CI job `real-pi` on Ubuntu runs one round of every tier and both suites with a debug build of this branch and the current pi release. It fails when a scripted turn does not complete, not on timing. Shared runners are too noisy for timing gates.

### What extensions cost pi

pi sends each subscribed event to the extension with its payload and a context snapshot, and waits for the reply. An extension that subscribes to an event it rarely uses pays that cost on every turn. Subscribe with `Extension::on_later` and `Host::subscribe_events` when a config or mode decides whether the extension needs the event, as `hooks`, `statusline` and `iterm2` do. Background work that reads the whole session branch, as `observational-memory` does, competes with the turn for pi's time.

## Native calls

`scripts/bench-runtime.py` measures direct extension calls without the agent loop: `todo` list calls, `tool-results` cleanup of 1,000 terminal lines, and startup with 1 and 22 extensions. Run `python3 scripts/bench-runtime.py --help` for the build commands.
