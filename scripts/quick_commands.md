# Quick Commands

Common commands for working on the code. [Development.md](../Development.md) explains them.

```bash
# Build (debug)
cargo build

# Build (release)
cargo build --release

# Run the CLI
cargo run -- --help

# Logging flags go before the subcommand
cargo run -- --log-level warn config
cargo run -- --debug config                      # debug logging
cargo run -- -v config                           # more detail on the terminal
cargo run -- --log-file ./nu.log config

# Tests
cargo test --workspace

# Linting & Formatting
cargo lint                        # clippy with warnings as errors
cargo lint-fix                    # clippy fixes
cargo fmt-check                   # check formatting without changes
cargo fmt --all                   # format all code

# Docs
cargo doc-private                 # API docs, in target/doc/nu_analytics/

# Clean
cargo clean
```
