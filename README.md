# chipsim

Rust `no_std` drivers for embedded parts, each paired with a register-level simulator so the driver
is tested on the host with no hardware. See [docs/DESIGN.md](docs/DESIGN.md) for the plan and
[AGENTS.md](AGENTS.md) for the working rules.

Status: work in progress. The `enc28j60` driver and the `enc28j60-sim` simulator exist. They have
been tested only against the simulator, never on hardware.

```sh
cargo test --workspace
cargo build -p enc28j60 --no-default-features --target thumbv7em-none-eabihf
```

---
generated_by: Claude Opus 5.5 (claude-opus-5-5)
