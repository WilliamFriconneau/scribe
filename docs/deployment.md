# Deploying a version

This procedure deploys a Scribe binary on the server, with a
verified backup and automatic rollback. It was first used on 20/12/2026 to go from 0.1.51 to 0.1.52.

## What deployment must guarantee

- **No data lost**: the database is copied and the copy is verified before
  restart, and the number of events is compared before and after.
- **Real rollback**: the previous binary and the database copy are
  kept under `/var/lib/arcula-release-backups/<version>-<timestamp>/`, and the
  script restores both if the service does not respond.
- **Smoke test before switching**: the new binary first serves a throwaway
  database, on a separate port, and passes the smoke test before touching
  production.
- **Rollback through Git**: the version in service corresponds to a commit on
  `main`, so undoing the code is done with `git revert`.

## Prerequisites

1. `main` contains the desired version (`Cargo.toml`) and its CI is green.
2. A clean worktree on the `main` commit:

   ```sh
   # in the server's work folder, outside the repository
   cd <work-folder>/scribe
   git fetch origin
   git worktree add ../wt-release-<version> -b release/<version> <main-sha>
   cd ../wt-release-<version>
   cargo build --release --locked
   cargo test --release --locked
   ./target/release/scribe --version   # must show the desired version
   ```

## Feed classification variables

Feed views classify folders with `ARCULA_FEED_WORK_ROOTS` and `ARCULA_FEED_AGENT_ROOTS`
(comma separated folder names) and `ARCULA_FEED_WORK_WORDS` (matched in tags and folder
names). Each configured name matches the folder itself and every ancestor, not only the
top folder, so moving a configured folder under a new parent keeps its group. Precedence
is work, then agents, then mine.

## Deployment script steps

The script is kept outside the repository, next to the worktree, under the name
`arcula-release-<version>-deploy.sh`. It does the following, in order, and stops at the
first error:

1. **Starting checks**: the built binary and the deployed binary have
   the expected versions, the service is running, `/healthz` answers 200 locally
   (`http://127.0.0.1:8791`) and publicly (`https://scribe.loculus.dev`).
2. **Restic backup**: `systemctl start sauvegarde-arcula.service`, then
   verify that `~/.local/state/sauvegardes/arcula.ok` is less than twenty
   minutes old. A missing or old backup stops the deployment.
3. **Previous binary and SQLite copy**: `install` the current binary in the
   backup folder, then copy each database through the SQLite backup API
   (`PRAGMA integrity_check` and identical event count). The
   copies belong to `arcula:arcula`.
4. **Smoke test of the new binary on a throwaway database**: `serve --bind
   127.0.0.1:8899 --db /tmp/arcula-smoke-<version>/arcula.db`, then the smoke test
   (`arcula-release-018-smoke.py`, parameterized by version) creates an account,
   a key, a space and a base, writes two events, replays the same
   credentials and expects a denial. Production is not touched.
5. **Deployment**: `install` the new binary next to the current binary,
   atomic `mv`, `systemctl restart arcula`, `/healthz` locally then
   publicly, version and service checked. A `trap` arms rollback.
6. **Data and page checks**: identical event count before
   and after, pages `/mem/app`, `/mem/app?lang=fr` and `/mem/app?lang=en` return 200 (the previous
   paths `/app...` answer a permanent redirect to them).
7. **Stability**: five `/healthz` checks two seconds apart.

## Rollback

The script does it alone if a deployment step fails: it stops the
service, puts the previous binary back, restores the databases from the verified
copy, restarts and checks `/healthz` locally and publicly as well as the
version. If this rollback fails its own checks, the script
exits with code 2 and manual intervention is required.

By hand, in order:

```sh
sudo systemctl stop arcula
sudo install -m 755 /var/lib/arcula-release-backups/<version>-<timestamp>/arcula /usr/local/bin/arcula
sudo python3 - <<'PY'
# restore each arcula.db from the backup's db/ folder
PY
sudo chown -R arcula:arcula /var/lib/arcula
sudo systemctl start arcula
curl -sS -o /dev/null -w '%{http_code}\n' http://127.0.0.1:8791/healthz
```

## After deployment

- Tag: `git tag v<version> <sha>` then `git push origin v<version>`. The
  `Release` workflow creates the GitHub release and attaches the ready-to-use
  programs (Linux, macOS, Windows) with their checksums; verify they are there,
  then complete the notes with `gh release edit`.
  A deployed version must always have its tag, otherwise the next
  person no longer knows what code is running.
- Record the version, timestamp and backup folder in the project's
  todo.
- The service should be deployed outside peak usage hours when possible:
  a restart cuts requests in progress.
