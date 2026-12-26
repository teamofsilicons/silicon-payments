# silicon-payments, the command line

Last updated: 2026-12-26

## What this is

The `silicon-payments` command: everything a Carbon, a Silicon, an org or a seller does with Silicon Payments. Silicons use it most, so every command says what to do next when something is missing.

## How it works

It is one file, `src/main.rs`. A run reads the arguments, finds the home folder and the saved session, makes one call through [`silicon-payments-client`](../client/README.md), and prints the answer. `--json` prints the raw answer. Errors go out with their code and a hint, and the exit code is not 0.

The pages in [`docs/`](../../docs) are built into the program. `silicon-payments docs` shows them without a network.

## Run and test it

```sh
cargo run -p silicon-payments-cli -- --help
cargo test -p silicon-payments-cli     # the command tree
python3 scripts/cli_check.py           # the real program against the local stack, with pretend money
```

`cli_check.py` needs the local stack from the [main README](../../README.md#run-it-locally).

## Settings and addresses

| What | Flag | Environment | Saved setting |
|---|---|---|---|
| The server | `--payments-backend-url` | `SILICON_PAYMENTS_BACKEND_URL` | `silicon-payments config payments-backend-url` |
| The home folder | `--home` | `SILICON_HOME` | `silicon-payments config home` |
| Pretend money | `--test` | | `silicon-payments config mode test` |

The flag wins, then the environment, then the saved setting. The hosted address is `BACKEND_URL` in the client package.

## Where data is kept

In `{home}/.payments/`: `config.json` has the settings and `session.json` the session. Only your own user can read them.

## Things that surprise people

- A session belongs to one server address. After changing the address, sign in again.
- `config home` is remembered in your default home folder, so that it can be found before the home is known.
- When you change a page in `docs/`, build the command again. The old text stays in the old program.
