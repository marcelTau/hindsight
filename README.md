# Hindsight

Hindsight is a self-hosted journal for Linux. Track habits, write daily reflections and compare your days over time.

| How you want to use Hindsight | Where to start |
| --- | --- |
| Keep one journal on a trusted computer | [Docker Compose](#start-with-docker-compose) or [native setup](#start-natively). Both start without sign-in by default. |
| Share a home server with separate private journals | [Try the household pilot](#try-the-household-pilot) or [run a persistent household](#run-a-persistent-household). |
| Join someone else's household | [Create your account](#join-an-existing-household) with an invitation code. |

## Using the journal

Record a note, a happiness score from 1 to 10 or a daily step total. The weekly review compares average scores above and below a step threshold. A total equal to the threshold goes into the higher group. A recorded zero counts. Days missing a score or a step total appear under **Excluded**.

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

Only the container uses `--container` to accept connections on its bridge interface. Keep the published port on loopback. This standalone configuration has no authentication. Local programs, Docker administrators and other containers on the same network may reach it. Avoid host networking, shared networks and public exposure. A remote server needs a separate access plan.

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

This section covers standalone uploads. For an invited account, use [Apple Health setup in household mode](#connect-apple-health).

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

For a shared server, see [Back up a household](#back-up-a-household). In native standalone mode, SQLite stores the journal at `~/.local/share/hindsight/journal.sqlite`. Keep your home directory, settings, backups and exports outside the checkout. The file contains private text and readings.

* **Online backup** for a native schema 7 journal with the current binary uses `hindsight --snapshot /absolute/path/to/new-directory`. Choose a fresh directory under an existing private parent outside the checkout. The command reads committed data, checks SQLite integrity and foreign keys, and exits without starting a server. Only keep the result on success. The database is unencrypted. Preserve a separate protected copy away from this disk.
* **Back up** after stopping the server. If SQLite sidecar files such as `journal.sqlite-journal` or `journal.sqlite-wal` remain, preserve the entire directory and resolve recovery before copying the database alone. Otherwise copy `journal.sqlite` to a new file in private storage with permissions 0600.
* **Restore** with the server stopped. Move the current journal directory aside, recreate it with permissions 0700 and copy the backup into it as `journal.sqlite` with permissions 0600. Restart, reopen a known date and check the weekly review before discarding the previous copy.

## Household mode

One Linux host can serve separate journals to people on a trusted home network. Each person signs in with a Hindsight username and password. Entries, habits, habit order, measurements and analytics belong to that account. The owner uses the same journal interface as everyone else. Anyone with access to the server's database or backups can read the underlying data, so protect those files.

### Join an existing household

1. Ask the person running Hindsight for the journal's HTTPS address, your username and a one-time invitation code. Keep the code private. It expires after 48 hours.
2. Connect to the home network and open the address on a permitted device. If the browser warns about the certificate, stop and ask the host operator to [check device trust](#connect-another-device).
3. On the signed-out page, choose **Create account**. Paste the invitation code and choose a password of at least 15 characters. The invitation already identifies your username.
4. Sign in with the supplied username and your new password. Choose **Open journal**. Your journal starts empty even if someone else has entries for today.

On a shared computer, save your changes and **Sign out** before handing it over. Tabs in one browser profile share a session. Use separate profiles to stay signed in to two accounts at once.

### Try the household pilot

**This demo deletes its journal and certificates when you stop it.** Use invented entries. For a journal you want to keep, see [Run a persistent household](#run-a-persistent-household).

Use the [native build prerequisites](#start-natively) plus Python 3 and OpenSSL. From the repository root, run

```sh
bash scripts/household-pilot.sh
```

Keep the terminal open and private. It prints the HTTPS address, a generated owner password and a member invitation. With Firefox and NSS `certutil` on a Linux desktop, the script opens a temporary profile that trusts the pilot certificate. Otherwise use a dedicated browser profile and the public certificate printed by the script.

1. Sign in as `sample-owner`, choose **Open journal** and look for today's paper-kite note.
2. Sign out and [join as a member](#join-an-existing-household) using the printed code and username `sample-member`. Save a different note for today.
3. Sign out and return as `sample-owner`. Confirm the original note is still there and the member's note is absent.

Press Ctrl+C in the terminal to end the demo. Each run creates a fresh household. After a [local build](#build-and-test), add `--use-build` to reuse the compiled program and frontend.

### Connect another device

The demo starts on the host alone. To test from another laptop or phone, stop the demo and start a fresh one with the host's private IPv4 address and a comma-separated list of permitted client addresses. Replace the placeholders and omit devices you don't need.

```sh
bash scripts/household-pilot.sh --lan HOST_IPV4 LAPTOP_IPV4,PHONE_IPV4
```

Use the printed journal address. Both HTTPS listeners accept the same list of devices, up to 16 addresses including the host. Keep port forwarding off. If a device's address changes, check the list before reconnecting.

Transfer only the **public CA certificate** to the test device. Compare its SHA-256 fingerprint with the one printed on the host before trusting it. Never transfer the private key or the whole pilot directory. Prefer a dedicated browser profile. Remove temporary trust when the test ends. See [Apple's certificate trust instructions](https://support.apple.com/en-us/102390) for iPhone.

For a persistent household, ask the operator for the public CA certificate and fingerprint for that installation. The demo certificate works only for its own run.

### Connect Apple Health

Install Health Auto Export on the iPhone and grant access to the measurements you want to sync. From your Hindsight account page, choose **Apple Health setup**. Scan the QR code or open the same page in Safari. The QR code contains the setup address. Sign in on the phone with the account that should receive the readings.

Choose **Create iPhone connection** and review the settings in Health Auto Export, or choose **Set up manually**. Run a manual upload with the phone unlocked and the server running. Check the setup page and Track for the result. Use fictional data for a disposable pilot.

The upload credential belongs to the account and device. Keep it private. **Replace iPhone connection** replaces the old credential. **Disconnect** revokes it. Scheduled uploads are optional. Background runs can be delayed, and the host must be awake to receive them.

[Health Auto Export setup guide](https://help.healthyapps.dev/en/health-auto-export/automations/rest-api/) · [Automation link guide](https://help.healthyapps.dev/en/health-auto-export/automations/deep-link/)

### Run a persistent household

The operator manages the journal directory, certificates, invitations and backups. This is a manual native setup. The default Compose file and `scripts/start.sh` start standalone mode.

1. [Build the application](#build-and-test). The commands below use `hindsight` for the built executable, normally `./backend/target/debug/hindsight` from the repository root. Keep the built frontend in place.
2. Start with a [verified standalone snapshot](#local-storage-and-backups) containing journal data. Preparation requires a nonempty schema 7 source. Stop writing to the original before taking the final snapshot. Later changes to the original do not transfer to the copy.
3. Prepare a new private directory outside the checkout. Replace the example paths and owner username. Keep the original snapshot. The command checks the copy and prints an instance ID. Record it separately and use it for all commands targeting this household.

```sh
hindsight --prepare-owner-journal /absolute/path/to/snapshot/journal.sqlite /absolute/path/to/new-directory sample-owner
```

The prepared owner starts pending and receives the existing journal. New members receive separate journals. If preparation fails, keep the source intact and retry in a fresh destination.

Enroll the owner once in a private Bash terminal. Replace the prepared directory and instance ID below. Enter the same password twice, using at least 15 characters. The prompts hide your input. Hindsight stores an Argon2id verifier and refuses to overwrite an enrolled password.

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

Issue the first invitation in a private terminal. This enables account management in the prepared copy. Replace `PREPARED_DIRECTORY` with the directory created above and `INSTANCE_ID` with its recorded ID.

```sh
hindsight --issue-household-invite PREPARED_DIRECTORY INSTANCE_ID sample-member
```

Start the full household server with the same directory on every restart. Supply a trusted PEM certificate chain with the host IPv4 address in its subject alternative names and a matching private key with permissions 0600. Choose distinct browser and upload ports. Include the host and permitted clients in `PEER_IPV4S`, separated by commas without spaces.

```sh
hindsight --household-pilot PREPARED_DIRECTORY INSTANCE_ID \
  CERT_PEM KEY_PEM HOST_IPV4:BROWSER_PORT UPLOAD_PORT PEER_IPV4S
```

The executable prints the browser URL first and the upload endpoint second. Unlike the demo script, this command retains the prepared directory when stopped. Verify the owner's sign-in and a known entry before sharing the browser URL, username and code privately with the invited person. Keep codes out of URLs, logs and screenshots. A restart requires everyone to sign in again.

Keep the server on a stable private address. Plan for certificate renewal, automatic startup and [household backups](#back-up-a-household) on the host. The demo script does not configure these for a persistent journal.

### Manage accounts

Run operator commands in a separate private terminal against the same prepared directory. Repeat the invitation command with a new username for each member. Reissuing a pending invitation invalidates its previous code.

For a forgotten password, issue a recovery code and give it privately to the account holder.

```sh
hindsight --issue-household-reset PREPARED_DIRECTORY INSTANCE_ID sample-member
```

On the signed-out page choose **Forgot your password?** and enter the code and a new password within 30 minutes. Resetting or changing a password ends that account's existing sessions.

To disable a member while retaining their journal, run

```sh
hindsight --disable-household-member PREPARED_DIRECTORY INSTANCE_ID sample-member
```

### Back up a household

Use an absolute path to a new directory under an existing private directory outside any Git checkout. The snapshot contains all members' journals and password verifiers. Protect it like the original database.

```sh
hindsight --snapshot-household PREPARED_DIRECTORY INSTANCE_ID NEW_DIRECTORY
```

To check recovery, run the full household command against `NEW_DIRECTORY` with the original instance ID and isolated ports. Use a separate browser profile because cookies for the same host can be shared across ports. Sign in, check a known day and restart the copy. Keep the original directory intact. The copy clears pending invitations, recovery codes and upload credentials. Reissue codes and reconnect phones if you switch to the restored copy.

### Test account screens in isolation

For development, use a fictional prepared directory with a trusted loopback certificate. Use the sign-in preview after owner enrollment and before issuing the first invitation. The account preview also allows invitation redemption and recovery after the first invitation is issued. Neither serves journal or upload routes. Run one at a time in a dedicated profile and stop it with Ctrl+C.

```sh
hindsight --household-signin-preview PREPARED_DIRECTORY INSTANCE_ID CERT_PEM KEY_PEM
```

```sh
hindsight --household-account-preview PREPARED_DIRECTORY INSTANCE_ID CERT_PEM KEY_PEM
```

## Contributing

Use invented data in tests, screenshots and bug reports. See [Contributing](CONTRIBUTING.md) for the branch and review workflow.
