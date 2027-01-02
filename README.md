# Hindsight

Hindsight is a single-user journal for Linux. Record a note, a happiness score from 1 to 10 or a daily step total. The weekly review compares average scores above and below a step threshold. A total equal to the threshold goes into the higher group. A recorded zero counts. Days missing a score or a step total appear under **Excluded**.

The **Appearance** selector in the header follows your system by default. Choose Light or Dark to override it. The preference stays in this browser when local storage is available.

**Track** opens on today’s local date. Choose a date to revisit a day. Drafts stay in this tab while you switch days or pages. Choose **Save entry** and wait for **Saved.** before refreshing or closing the tab. If a save fails, keep the page open and retry with the server running.

**Measurements** shows steps, weight, calories (kcal), protein (g) and caffeine (mg) on Track. Choose any of them in Analytics → Trends. Steps are read-only on Track. Saving an entry leaves imported totals unchanged. Use Add to record other measurements separately from the journal draft.

The last valid edit or upload wins for each daily measurement. This includes decreases, zero, and a phone upload after a manual change or clear. A delayed upload can replace a newer observation because arrival order decides. Missing measurements leave existing values alone. Refresh measurements to see changes. Analytics uses every recorded value immediately, including today's running totals.

**Tags** are reusable across dates. Type a tag or choose a suggestion and press **Add tag**. **Save entry** also includes the tag still in the field. Removing a tag from one day keeps it available for reuse.

**Add a reflection** shows optional questions. Pick any number and save an answer on its own or alongside your notes. Clear an answer or choose **Remove answer**, then save the entry to remove it. An unanswered question says nothing about your mood.

**Manage questions** lets you create, edit or permanently archive questions separately from saving the entry. **Browse answers** includes archived questions. Each response keeps the wording you picked, even if you correct the answer later. Select a date to open the day.

Drag the handle beside a habit in Track to move its row. You can also tap the handle for Up and Down buttons or focus it and use the arrow keys. Your journal remembers one order across weeks and devices. Weekly and Trends use that order too. New habits appear at the end. Moving a row leaves its dates and marks untouched.

**Habits** start on the selected date by default. Choose an earlier **Start date** when creating a habit or use **Edit** and **Save habit** to extend it back. The start can only move earlier. Unticked active days count as No. Tick or untick a box in the weekly table to save it immediately. Use the week arrows to backfill earlier dates while keeping the current journal entry open. Select a column heading to open that date. A dash means the habit was inactive. Use **Edit** to rename a habit across all dates or archive it after the selected day. Existing marks remain editable.

**Weekly** in Analytics shows the selected week. Choose Steps or a habit under **Compare by** and press **Apply**. For a habit, compare average happiness on Yes and No days. A tick counts as Yes. An empty box or an older skip counts as No. Days without a score are excluded. Dates outside the active period appear separately. Archived habits stay available. Select a weekday to edit its entry. After saving, use **Analytics** or browser Back to see updated averages for the same comparison. Bookmark either page to reopen a date or a week and comparison. The URL omits entry contents.

**Trends** in Analytics opens on the current month through today. Choose a calendar range or enter inclusive custom dates, then turn on the measurements and habits you want to line up. Select a date on a chart or use the inspector. Automatic smoothing uses monthly averages for Year and adjusts to the length of other ranges. Choose Raw for daily values or a trailing 7-, 14- or 30-day average. Bars show the chosen daily value or average. In kilograms, the weight axis fits the visible readings with 10% of their range on either side and a minimum span of 0.4 kg before rounding the lower limit down and the upper limit up to whole kilograms. Compare the tops of the bars against the axis labels because the scale can start above zero. A short baseline mark represents zero. Daily habits use tall bars for Yes, short solid bars for No and dashes for inactive days. Moving and monthly habit averages show the percentage of active days checked. Use **Chart details and coverage** below the daily observations to see sample counts, exclusions, moving windows and baseline averages. Weight averages give each day with a weigh-in equal weight.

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

Back up before upgrading. The first launch migrates the journal to schema version 7 in one transaction. For each daily total the most recently inserted current or pending reading becomes active. Retired rows remain historical. Reload open browser tabs after upgrading. Older versions require a pre-upgrade backup.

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
* To use one automation, add `"daily_weight": {"name":"Scale","alias":"summary"}` to the daily profile, replacing the example source. Enable daily summaries. Send one weight average per day at local midnight in kg or lb. Track labels it **Daily average** without inventing a weigh-in time. An incoming daily average replaces all current weigh-ins for that day, even when replaying an earlier average. Adding an individual reading replaces the daily average. Individual readings at distinct times remain separate. A correction at the same instant replaces that reading.
* Send JSON v2 health metrics to `POST /imports/v1/health` using an Authorization bearer header. Use daily midnight totals for step count in counts and dietary energy in kcal or kJ. Send individual weight readings in kg or lb with summarization off. The weight profile accepts either `weight_body_mass` or `weight` as the metric name. Use one per upload. Both names share the same duplicate checks. See the invented request examples in [the receiver tests](backend/tests/imports.rs).

For scheduled daily summaries, choose the Default range to include yesterday and today. Reselect Day grouping after changing the range. No custom range header is needed.

Requests are limited to 256 KiB and 512 points, including skipped groups. The receiver skips unknown metrics and metrics disabled for the upload profile. Check `docker compose logs journal` for skipped names. Logs omit readings and sources and redact unusual labels. Keep these logs private.

For local troubleshooting only, mount a private tmpfs at `/diagnostics` (mode 0700, UID and GID 10001) and set `HINDSIGHT_DEBUG_UPLOAD=1` inside the receiver container. Read the latest completed upload with `docker compose exec journal cat /diagnostics/latest.json`. This formatted JSON contains sensitive readings and source names, the completion time and HTTP status. It includes skipped groups and rejected JSON payloads. Invalid JSON gets a placeholder. Requests that fail authentication, header checks or the body size limit leave the previous snapshot unchanged. Check the timestamp. Headers are never copied. Keep the output out of logs and tickets. Remove the setting and recreate the container to disable capture and discard the snapshot.

Successful imports return 204 with no body. An export containing only unknown metrics returns 204 without saving readings. If recognized metrics are present but none are enabled, the receiver returns 422 to flag a profile mismatch. Invalid enabled measurements or malformed envelopes still reject the whole request. Missing data leaves saved values alone.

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

* **Online backup** for a native schema 7 journal with the current binary uses `hindsight --snapshot /absolute/path/to/new-directory`. Choose a fresh directory under an existing private parent outside the checkout. The command reads committed data, checks SQLite integrity and foreign keys, and exits without starting a server. Only keep the result on success. The database is unencrypted. Preserve a separate protected copy away from this disk.
* **Rehearse household preparation** with `hindsight --prepare-owner-journal /absolute/path/to/snapshot/journal.sqlite /absolute/path/to/new-directory sample-owner`. Use a verified standalone schema 7 snapshot and a fresh destination outside the checkout. The command reads the snapshot, migrates a separate copy, and checks legacy row parity and ownership before writing the instance marker. It exits without starting a server. The staged owner starts pending. Keep the original snapshot and the prepared directory private. If preparation fails, keep the original snapshot and choose a new destination for the next attempt.

* **Back up** after stopping the server. If SQLite sidecar files such as `journal.sqlite-journal` or `journal.sqlite-wal` remain, preserve the entire directory and resolve recovery before copying the database alone. Otherwise copy `journal.sqlite` to a new file in private storage with permissions 0600.
* **Restore** with the server stopped. Move the current journal directory aside, recreate it with permissions 0700 and copy the backup into it as `journal.sqlite` with permissions 0600. Restart, reopen a known date and check the weekly review before discarding the previous copy.

### Enroll the staged household owner

Use `hindsight --enroll-owner-journal` with the prepared directory and the instance ID printed during preparation. Keep that ID independently of the directory so you can confirm you’re enrolling the intended copy. The command accepts two matching password lines over standard input, saves an Argon2id verifier and refuses to replace credentials once enrolled. Use at least 15 characters.

From a Bash terminal, set the directory and replace the instance ID placeholder. The prompts below hide both password entries.

```bash
(
  set +x +a
  unset owner_password owner_confirmation
  IFS= read -r -s -p 'New owner password: ' owner_password || exit
  printf '\n' >&2
  IFS= read -r -s -p 'Confirm owner password: ' owner_confirmation || exit
  printf '\n' >&2
  printf '%s\n%s\n' "$owner_password" "$owner_confirmation" |
    hindsight --enroll-owner-journal /absolute/path/to/prepared-directory INSTANCE_ID
)
```

### Preview household sign-in on loopback

Use a prepared, enrolled rehearsal directory with fictional entries and its independently recorded instance ID. Provide a browser-trusted server certificate with an IP subject alternative name for `127.0.0.1`, its PEM chain and the matching PEM private key with permissions 0600. Keep these files outside the checkout. This example assumes your browser already trusts the issuing CA.

```sh
hindsight --household-signin-preview /absolute/path/to/prepared-directory INSTANCE_ID \
  /absolute/path/to/chain.pem /absolute/path/to/key.pem
```

Run one preview at a time in a dedicated browser profile. HTTPS cookies for `127.0.0.1` are shared across ports. Open the printed HTTPS address on the same computer. Verify the connection is trusted before entering the rehearsal credentials. Sign in, reload to check the session and use **Sign out**. The preview runs on a fresh loopback port and serves the sign-in screen and session endpoints only. Stop it with Ctrl+C.

### Rehearse member enrollment and recovery

Start with a separate fictional rehearsal directory and enroll its staged owner first. Issuing the first invitation upgrades that prepared database for account management. The account preview changes account credentials in this directory and keeps sessions in memory.

```sh
hindsight --issue-household-invite /absolute/path/to/prepared-directory INSTANCE_ID sample-member
hindsight --household-account-preview /absolute/path/to/prepared-directory INSTANCE_ID \
  /absolute/path/to/chain.pem /absolute/path/to/key.pem
```

Give the login and one-time code to the intended tester privately. The tester opens the household home page while signed out, selects **Create account**, pastes the code and chooses a password, then signs in as `sample-member`. Invitations expire after 48 hours. Reissuing a code invalidates the previous one. Keep codes out of links, logs and shared terminal output.

Run the operator commands from a separate terminal while the preview is open:

```sh
hindsight --issue-household-reset /absolute/path/to/prepared-directory INSTANCE_ID sample-member
hindsight --disable-household-member /absolute/path/to/prepared-directory INSTANCE_ID sample-member
```

Exercise reset before disable. Reset codes expire after 30 minutes. The tester signs out, then uses **Recover access** to enter the new code and password. Redeeming a reset code or changing a password ends that account's existing sessions. Disabling the member also invalidates their codes and preserves their data. The preview has no journal or Apple Health routes.

### Try the household pilot

From the Hindsight checkout, run `bash scripts/household-pilot.sh`. The command builds the locked project, creates a fictional journal, and prints the journal URL, owner password, and a one-use member invitation. Keep the terminal open. On Linux with Firefox and `certutil` installed, it opens a temporary Firefox profile with the pilot certificate already trusted. The pilot removes its temporary journal and certificates when it stops.

1. Sign in as `sample-owner` and open the journal. Track should show a paper-kite note for today.
2. Sign out. Choose **Accept an invitation**, paste the member code and set a password. Sign in as `sample-member`. Today should be blank. Save a different note on the same date.
3. Switch back to the owner and confirm the owner still sees the paper-kite note. Try this with two tabs and use Back after signing out.
4. Open **Apple Health setup**. The QR opens the same setup page on an iPhone, where you sign in to the account receiving the readings. Create the connection and review its settings in Health Auto Export. The app also provides a manual setup option. For a phone rehearsal, use a test source you are comfortable sending to the disposable journal. [Health Auto Export setup guide](https://help.healthyapps.dev/en/health-auto-export/automations/rest-api/) · [Automation link guide](https://help.healthyapps.dev/en/health-auto-export/automations/deep-link/)

The default pilot stays on the host laptop. To test from a second laptop or iPhone, stop that run and start with `bash scripts/household-pilot.sh --lan HOST_IPV4 LAPTOP_IPV4,IPHONE_IPV4`. Use addresses on the trusted home network and keep port forwarding off. The browser and upload listeners use separate ports and accept connections only from the listed peers and the server's own address. Verify the pilot CA fingerprint against the terminal before trusting the public certificate on a test device. Use an isolated browser profile where supported. On iPhone, remove the temporary trust after the rehearsal. Keep the host on the same address during the test. [Apple certificate trust instructions](https://support.apple.com/en-us/102390)

The pilot runs alongside the existing single-user installation. It uses its own directory, certificate and listeners. The prepared directory and instance ID printed in the terminal can be used with the invitation, reset and disable commands above.

Use `hindsight --snapshot-household PREPARED_DIRECTORY INSTANCE_ID NEW_DIRECTORY` to verify recovery into a new private directory outside the checkout. To rehearse a restore, start another isolated pilot pointing to that directory with the same independently recorded instance ID and fresh ports. The snapshot preserves both journals and their sign-in passwords. Issue new invitations and reconnect phones, since the copy removes outstanding setup and reset codes and upload credentials. Both directories remain available so you can return to the original rehearsal.

Use invented data in tests, screenshots and bug reports. See [Contributing](CONTRIBUTING.md) for the branch and review workflow.
