# Hindsight

Hindsight is a single-user journal for Linux. Record a note, a happiness score from 1 to 10 or a daily step total. The weekly review compares average scores above and below a step threshold. A total equal to the threshold goes into the higher group. A recorded zero counts. Days missing a score or a complete total appear under **Excluded**.

## Start the journal

Use a Linux account you trust, a C compiler and linker, Rust and Cargo 1.96.0 (pinned in `backend/rust-toolchain.toml`), Node.js 22.23.4 and npm 10.9.9. From the repository root, run

```sh
bash scripts/start.sh
```

Open [http://127.0.0.1:3000](http://127.0.0.1:3000) when the server prints the address. Axum serves the built Svelte interface and the API together. The server listens only on loopback and has no authentication. Other users and programs on this computer may also reach it. Keep it off shared machines and avoid port forwarding.

The journal opens on today's local date and its Monday–Sunday week. A new journal starts empty. Choose **Save entry** and wait for **Saved.** before closing the page. Select a weekday in the review to reopen it. If a save fails, keep the page open and retry with the server running. Stop the server with Ctrl+C.

## Build and test

For a build without starting the journal, run `bash scripts/start.sh --build-only`. The equivalent manual steps from the repository root are

```sh
(cd frontend && npm ci --ignore-scripts && npm run build)
(cd backend && cargo build --locked)
```

Use `(cd backend && cargo run --locked)` to start the built journal. Rebuild the frontend and restart after interface changes. If an older npm shadows the pinned npm beside Node in `/usr/bin`, prepend `/usr/bin` to `PATH` inside the frontend subshell only.

To try a disposable journal after building, use fictional data and open the printed URL. Keep the temporary directory path if you want to restart with the same data.

```sh
journal_home=$(mktemp -d /tmp/hindsight.XXXXXXXX) &&
  HOME="$journal_home" ./backend/target/debug/hindsight --port 0
```

With both builds complete and Google Chrome installed, run the checks from the repository root.

```sh
(cd backend && cargo test --locked)
(cd frontend && npm run format && npm run typecheck && npm run lint && npm test)
```

## Local storage and backups

SQLite stores the journal at `~/.local/share/hindsight/journal.sqlite`. Keep your home directory, settings, backups and exports outside the checkout. The file contains private text and readings.

* **Back up** after stopping the server. If SQLite sidecar files such as `journal.sqlite-journal` or `journal.sqlite-wal` remain, preserve the entire directory and resolve recovery before copying the database alone. Otherwise copy `journal.sqlite` to a new file in private storage with permissions 0600.
* **Restore** with the server stopped. Move the current journal directory aside, recreate it with permissions 0700 and copy the backup into it as `journal.sqlite` with permissions 0600. Restart, reopen a known date and check the weekly review before discarding the previous copy.

Use invented data in tests, screenshots and bug reports. See [Contributing](CONTRIBUTING.md) for the branch and review workflow.
