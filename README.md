# Hindsight

Hindsight is a single-user journal for Linux. Record a note, a happiness score from 1 to 10 or a daily step total. The weekly review compares average scores above and below a step threshold. A total equal to the threshold goes into the higher group. A recorded zero counts. Days missing a score or a complete total appear under **Excluded**.

**Track** opens on today’s local date. Choose a date to revisit a day. Drafts stay in this tab while you switch days or pages. Choose **Save entry** and wait for **Saved.** before refreshing or closing the tab. If a save fails, keep the page open and retry with the server running.

**Measurements** shows steps, weight, calories (kcal), protein (g) and caffeine (mg) on Track. Choose any of them in Analytics → Trends. Use the daily steps field and **Save entry** to correct steps. Confirm a partial total in Measurements to keep its source. Use the Add button for a measurement to record it separately from the journal draft. Check **Food log is complete** only when the total covers the full day. For conflicting readings, review the source and time before replacing a value or keeping a separate weigh-in. Automatic phone delivery is not enabled.

Today's imported steps and nutrition totals update automatically when the same feed sends a higher running total. Refresh measurements to see the change. If an earlier version queued the increase, send the latest total again. The day stays partial and out of completed-day averages. You can confirm it on a later day or opt into automatic completion for a verified daily feed. New decreases, different feeds and changes to manual or completed totals still need review.

**Tags** are reusable across dates. Type a tag or choose a suggestion and press **Add tag**. **Save entry** also includes the tag still in the field. Removing a tag from one day keeps it available for reuse.

**Add a reflection** shows optional questions. Pick any number and save an answer on its own or alongside your notes. Clear an answer or choose **Remove answer**, then save the entry to remove it. An unanswered question says nothing about your mood.

**Manage questions** lets you create, edit or permanently archive questions separately from saving the entry. **Browse answers** includes archived questions. Each response keeps the wording you picked, even if you correct the answer later. Select a date to open the day.

**Habits** start on the selected date. Tick or untick a box in the weekly table to save it immediately. Use the week arrows to backfill earlier dates while keeping the current journal entry open. Select a column heading to open that date. A dash means the habit was inactive. Use **Edit** to rename a habit across all dates or archive it after the selected day. Existing marks remain editable.

**Weekly** in Analytics shows the selected week. Choose Steps or a habit under **Compare by** and press **Apply**. For a habit, compare average happiness on checked and unchecked days. An empty box and an older skip both count as unchecked. Days without a score are excluded. Dates outside the active period appear separately. Archived habits stay available. Select a weekday to edit its entry. After saving, use **Analytics** or browser Back to see updated averages for the same comparison. Bookmark either page to reopen a date or a week and comparison. The URL omits entry contents.

**Trends** in Analytics opens on the current month through today. Choose a calendar range or enter inclusive custom dates, then turn on the measurements and habits you want to line up. Select a date on a chart or use the inspector. Automatic smoothing uses monthly averages for Year and adjusts to the length of other ranges. Choose Raw for daily values or a trailing 7-, 14- or 30-day average. Bars show the chosen daily value or average. A short baseline mark represents zero. An outline on a measurement shows a partial total. Daily habits use tall bars for checked days, short outlines for unchecked days and dashes for inactive days. Moving and monthly habit averages show the percentage of active days checked. Use **Chart details and coverage** below the daily observations to see sample counts, exclusions, moving windows and baseline averages. Partial step and food totals stay visible in the daily details and are excluded from averages. Weight averages give each day with a weigh-in equal weight.

Choose **Percent change** and apply inclusive baseline dates to compare each chart against its own average for that period. Bars above and below zero show increases and decreases. This view makes small changes in weight easier to see. Daily habit marks remain categorical. The daily details keep their original units. Open a date to edit it in Track, then use **Analytics** or browser Back to reload the range and chart settings.

## Start with Docker Compose

Use Docker Engine 28 or newer on a trusted Linux host with Compose (tested with 5.8.0). Older engines have a [localhost publishing caveat](https://docs.docker.com/engine/network/port-publishing/). Stop any native instance first. From the repository root, run

```sh
docker compose up -d --build
```

Open [http://127.0.0.1:3000](http://127.0.0.1:3000). The first build downloads pinned base images and builds the UI and Rust server. Repeat the command after reviewing an update. Use `docker compose logs journal` to investigate startup problems and `docker compose down` to stop and remove the container.

**Compose starts with its own empty journal.** The default project stores SQLite in the `hindsight_journal-data` volume. Container replacement and ordinary `down` preserve it. **Do not use `down -v` or prune this volume** if you want to keep the entries. Native data stays separate. Changing the Compose project name selects a different volume.

Only the container uses `--container` to accept connections on its bridge interface. Keep the published port on loopback. The app has no authentication. Local programs, Docker administrators and other containers on the same network may reach it. Avoid host networking, shared networks and public exposure. A remote server needs a separate access plan.

### Back up and restore Compose data

Back up before upgrading. The first launch with nutrition support migrates the journal to schema version 6 in one transaction. Older versions require a pre-upgrade backup.

Stop writes and copy the entire journal directory to private storage outside Git. Keep the backup path printed below.

```sh
backup=$(mktemp -d "$HOME/hindsight-backup.XXXXXXXX") &&
  docker compose stop journal &&
  docker compose cp journal:/data/.local/share/hindsight/. "$backup/" &&
  printf '%s\n' "$backup"
```

For a normal backup, restart with `docker compose start journal`. To test a restore, leave the original stopped. Check the backup contains a nonempty `journal.sqlite` and no SQLite journal or WAL sidecars. If sidecars remain, preserve all files and resolve recovery before using the single database file.

The following commands use a new project named `recovered` and refuse to replace an existing journal directory. Set `backup` to the saved directory if using another shell.

```sh
test -s "$backup/journal.sqlite" &&
  test ! -e "$backup/journal.sqlite-journal" &&
  test ! -e "$backup/journal.sqlite-wal" &&
  docker compose -p recovered build &&
  docker compose -p recovered run --rm --no-deps -T --entrypoint sh journal -ec '
    umask 077
    mkdir -p "$HOME/.local/share"
    mkdir "$HOME/.local/share/hindsight"
    cat > "$HOME/.local/share/hindsight/journal.sqlite"
  ' < "$backup/journal.sqlite" &&
  docker compose -p recovered up -d
```

Check a known day and its comparison. Use `docker compose -p recovered down` followed by `docker compose start journal` to return to the original. Edits to the two copies are independent.

## Start natively

Use a Linux account you trust, a C compiler and linker, Rust and Cargo 1.96.0 (pinned in `backend/rust-toolchain.toml`), Node.js 22.23.4 and npm 10.9.9. From the repository root, run

```sh
bash scripts/start.sh
```

Open [http://127.0.0.1:3000](http://127.0.0.1:3000) when the server prints the address. Axum serves the built Svelte interface and the API together. The server listens only on loopback and has no authentication. Other users and programs on this computer may also reach it. Keep it off shared machines and avoid port forwarding.

Stop the server with Ctrl+C.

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

## Local import testing

The optional receiver listens separately on `127.0.0.1:3001`. Leave it disabled for normal use. This development listener uses HTTP on loopback. Keep it off the network and use only synthetic data. No port forwarding or phone setup is needed.

For a native test, set `HINDSIGHT_IMPORT_CONFIG` to an absolute path outside the checkout before starting the server. Use a private JSON file with permissions 0600. The file contains an array of one or two profiles.

* Each profile needs a distinct `token` of 32 random bytes encoded as 64 hex characters. Keep credentials out of the repository, command line and logs. Restart after replacing a token to revoke the old one. Unset the variable and restart to disable imports.
* A daily profile accepts any combination of `steps`, `energy`, `protein`, `caffeine` and `daily_weight`. A separate profile accepts only individual `weight` readings. Each of those keys maps to an object containing the exact source `name` and a stable `alias` for display. Use up to 64 letters, digits, underscores or hyphens. The alias `manual` is reserved. The optional `allow_missing` flag defaults to false. Enable it only for a verified single-source summary that omits its source.
* For a trusted exporter that combines sources, set `"allow_any_source": true` inside each daily metric that uses a combined summary. This skips exact `name` matching for nonblank source labels without control characters. Hindsight stores the configured alias only. Missing labels still require `allow_missing`. Multiple totals for one day in a request are rejected because their counts may overlap. Individual weight imports cannot enable this option.
* For daily nutrition use `dietary_energy` in kcal or kJ, `protein` in g and `caffeine` in mg. The importer also accepts `dietary_protein` and `dietary_caffeine`. It divides kilojoules by 4.184 to store kcal. It converts protein in mg to g and caffeine in g, µg or mcg to mg. Each group must have at most one total per local day, dated at midnight. Missing data stays unknown and an explicit zero is preserved.
* To use one automation, add `"daily_weight": {"name":"Scale","alias":"summary"}` to the daily profile, replacing the example source. Enable daily summaries. Send one weight average per day at local midnight in kg or lb. Track labels it **Daily average** without inventing a weigh-in time. A new value from the same feed replaces its earlier average. Replays of previously seen values do not undo changes. To correct a summary, clear it or add an individual weigh-in. Analytics prefers individual readings when both are present.
* Send JSON v2 health metrics to `POST /imports/v1/health` using an Authorization bearer header. Use daily midnight totals for step count in counts and dietary energy in kcal or kJ. Send individual weight readings in kg or lb with summarization off. The weight profile accepts either `weight_body_mass` or `weight` as the metric name. Use one per upload. Both names share the same duplicate checks. See the invented request examples in [the receiver tests](backend/tests/imports.rs).

### Automatic completion for a daily feed

Use a dedicated daily summary automation with the Default date range (yesterday and today), Day grouping, and batching off. Reselect Day after changing the range. Verify that both days arrive in one request before adding the custom header `X-Hindsight-Range: default-daily`. This header asserts that the earlier date covers a full local day. Omit it for partial windows, manual date ranges and other feeds. A full export cannot establish whether every meal was logged.

The receiver requires exactly two consecutive local midnight dates in enabled groups, allowing 23–25 hours across a clock change. Only matching current step and nutrition totals actually included for the earlier date become complete. Unchanged totals count, including zero. Missing days, manual edits, disputed totals and corrections stay protected. Today's running totals remain partial. If the laptop misses a run, repeat the same export while that date is still covered. Older partial days can be checked and confirmed in Track.

Requests are limited to 256 KiB and 512 points, including skipped groups. The receiver skips unknown metrics and metrics disabled for the upload profile. Check `docker compose logs journal` for skipped names. Logs omit readings and sources and redact unusual labels. Keep these logs private.

For local troubleshooting only, mount a private tmpfs at `/diagnostics` (mode 0700, UID and GID 10001) and set `HINDSIGHT_DEBUG_UPLOAD=1` inside the receiver container. Read the latest completed upload with `docker compose exec journal cat /diagnostics/latest.json`. This formatted JSON contains sensitive readings and source names, the completion time and HTTP status. It includes skipped groups and rejected JSON payloads. Invalid JSON gets a placeholder. Requests that fail authentication, header checks or the body size limit leave the previous snapshot unchanged. Check the timestamp. Headers are never copied. Keep the output out of logs and tickets. Remove the setting and recreate the container to disable capture and discard the snapshot.

Successful imports return 204 with no body. An export containing only unknown metrics returns 204 without saving readings. If recognized metrics are present but none are enabled, the receiver returns 422 to flag a profile mismatch. Invalid enabled measurements or malformed envelopes still reject the whole request. A conflicting reading awaits review on Track. Missing data leaves saved values alone.

## Optional HTTPS uploads with Compose

This opt-in configuration is for a trusted private network on Linux. Only the import service publishes an additional port. The journal stays at `127.0.0.1:3000` and uses the same Compose volume. Never run the container-only flags directly on the host. Phone compatibility, network isolation and certificate trust need verification on your devices before live use.

1. Back up the journal. Reserve stable private IPv4 addresses for the laptop and phone on the trusted network. Keep the guest network isolated and router port forwarding off. Restrict access to the phone in the network firewall. [Docker port publishing](https://docs.docker.com/engine/network/port-publishing/) can affect firewall behavior. The listener also checks the actual TCP peer and requires a separate bearer credential. A proxy or network that rewrites the phone address may prevent access. Do not allow the gateway as a workaround.
2. Choose a stable local hostname resolving to the laptop's reserved address. Obtain a server certificate for that hostname from an issuer trusted by both devices. Use a matching DNS subject alternative name, a current validity period and server authentication usage. See [Apple's certificate requirements](https://support.apple.com/en-us/103769). For a private issuer, verify the root fingerprint separately before trusting the public root. On Linux use a dedicated CA file with `curl --cacert`. On iPhone install the verified public certificate profile and check **Settings → General → About → Certificate Trust Settings** per [Apple's trust guide](https://support.apple.com/en-us/102390). Trusting a root has device-wide effects. Keep the issuer's private key offline. Never bypass verification.
3. Put three files in a private directory outside the checkout. Use `chain.pem` for the server certificate followed by intermediates, `key.pem` for its unencrypted PEM key and `profiles.json` for the upload profiles described above. Only these files are mounted, read-only. The container runs as UID 10001. Give that UID read access to the files, with mode 0400 for the key and profiles. Check host UID mappings and SELinux labeling if access is denied. Avoid exposing the directory to other users.
4. Set `HINDSIGHT_UPLOAD_DIR` to the absolute directory path, `HINDSIGHT_UPLOAD_BIND` to the laptop's private IPv4 and `HINDSIGHT_UPLOAD_PEER` to the phone's private IPv4 in the shell. Keep these settings outside Git. Start with a synthetic test profile. Run from the repository root.

```sh
docker compose -f compose.yaml -f compose.uploads.yaml config --quiet
docker compose -f compose.yaml -f compose.uploads.yaml up -d --build
docker compose -f compose.yaml -f compose.uploads.yaml port journal 3000
docker compose -f compose.yaml -f compose.uploads.yaml port journal 3443
```

Check that the first mapping is loopback and the second uses only the chosen address. From the permitted phone, verify HTTPS without a certificate warning. Use `https://<local-hostname>:3443/imports/v1/health`. Check that POST without credentials returns 401, a valid synthetic POST returns 204, a repeat leaves one reading and requests for the journal or its APIs return 404 on this port. Verify that port 3000 is unreachable from the phone and that a guest device cannot establish a connection to either service. Stop if any boundary fails.

After a restart, repeat the checks. To rotate credentials or renew certificates, replace the private files and recreate with both Compose files and `up -d --force-recreate`. Verify old credentials fail. To disable uploads, run `docker compose -f compose.yaml up -d --force-recreate` with the same project name. Verify port 3443 is gone, the journal still opens locally and the data is intact. Remove any temporary certificate trust when the trial ends.

## Local storage and backups

SQLite stores the journal at `~/.local/share/hindsight/journal.sqlite`. Keep your home directory, settings, backups and exports outside the checkout. The file contains private text and readings.

* **Back up** after stopping the server. If SQLite sidecar files such as `journal.sqlite-journal` or `journal.sqlite-wal` remain, preserve the entire directory and resolve recovery before copying the database alone. Otherwise copy `journal.sqlite` to a new file in private storage with permissions 0600.
* **Restore** with the server stopped. Move the current journal directory aside, recreate it with permissions 0700 and copy the backup into it as `journal.sqlite` with permissions 0600. Restart, reopen a known date and check the weekly review before discarding the previous copy.

Use invented data in tests, screenshots and bug reports. See [Contributing](CONTRIBUTING.md) for the branch and review workflow.
