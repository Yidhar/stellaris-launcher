# stellarismod.com

How the launcher works with stellarismod.com, the community site of this launcher. The site's side is its `docs/LAUNCHER_API.md`
(github.com/Yidhar/stellarismod-wiki); the code here is `stl-core/src/site.rs` (links, API, account, playsets, wiki entries),
`stl-core/src/relay.rs` (one window), `stl-gui/src/site_ui.rs` and `stl-cli/src/site_cmd.rs`.

## `stl://` links

Registered for the current user under `HKCU\Software\Classes\stl` (`"<exe>" "%1"`): by the setup (`installer/stellaris-launcher.iss`),
or by the first start of a copy from the zip (`install::register_scheme`; a build under `target\` never registers). Uninstalling removes it.

| Link | What happens after "Go ahead" |
|---|---|
| `stl://playset/import?url=<site>/api/v1/playsets/<id>/export` | the playset is made; Workshop mods it lacks are subscribed to and downloaded, the site's packages and plugins downloaded and checked |
| `stl://playset/import?data=<base64url JSON>` | the same, for a playset carried in the link (at most 12 KB of base64url) |
| `stl://playset/add-mod?id=mod/ugc_<id>.mod` | the mod goes into the active playset (subscribed to first when it is not here) |
| `stl://mod/install-r2?id=<item>&version=<v>` | a package the site hosts: a plugin is installed as a plugin; a mod goes to `mod/<name>/` with its descriptor, into the active playset |
| `stl://plugin/install?id=<id>&version=<v>&sha256=<hex>` | the plugin, from the site's `plugins.jsonl` (a `sha256` in the link must be the site's) |
| `stl://index/add?url=<https URL>` | the plugin index is read from then on |
| `stl://account/link?code=<64 hex>&site=<site>` | the launcher signs in with the account the site allowed |

**A link only asks.** Any web page can open one, so the window shows what the link would do — the playset's mods and where each comes
from, the plugin with its download and SHA-256, the index URL — and changes nothing until you go ahead. `parse_link` checks every value
first: ids are `[A-Za-z0-9._-]` (no paths), descriptors `mod/<name>.mod`, playset URLs only the site's export path, index URLs https, the
sign-in code 64 hex digits for this site. Downloads must be https and match their SHA-256; a playset's mods are checked the same way
(`parse_export`). The command line asks the same questions on the terminal (`stl open <link>`, `--yes` to skip them).

**One window.** A start with a link while a window is open hands the link over a named pipe of this user
(`\\.\pipe\stellaris-launcher-links-<user>`, local clients only) and ends; the window comes to the front with the link's sheet. Without an
open window the start opens one and shows the sheet.

## The account

Device code: `POST /launcher/link` → the window shows the code and opens the site's page, where the member allows it; the launcher asks
`POST /launcher/token` every few seconds until it is allowed (`200`), refused (`403`) or ran out (`410`). The token
(`stl_…`) is kept in `%APPDATA%\stellaris-launcher\site-account.dat`, encrypted with DPAPI for the Windows user. Any `401` forgets it
(the member removed it on the site, or the account changed). Signing out calls `POST /auth/logout`. No `Origin` header is ever sent.

## Wiki entries

After an upload to the Workshop, a signed-in launcher offers "create its entry on stellarismod.com" (`stl wiki-entry <mod>` on the command
line): `GET /creator/workshop/<id>` (stop when it is listed or waits for review), a category (`GET /creator/categories`, the suggested one
first), optionally the mod's pages read from its files (`POST /creator/parse` with a zip of `common`, `events`, `localisation` in Simplified
Chinese and English, and `interface/*.gfx`) and their pictures (`POST /creator/icons` in batches of at most 400 files and 12 MB), then
`POST /creator/entries` with the Workshop requirements as relations. A member's entry waits for an admin (`202`).

## Plugin download counts

Plugins are downloaded from the mirrors, R2 or GitHub, never through the site, so the site counts them when the launcher says so: after
every plugin installed (`pluginindex::install`: an index, a site link, a playset) or updated (`updates::apply`), on a thread of its own,
`POST /api/v1/stats/plugin-download` with

```json
{ "id": "stellaris-live2d", "version": "0.2.1", "sha256": "a040…", "kind": "install", "origin": "site", "launcher": "0.1.14" }
```

`kind` is `install` or `update`; `origin` where it was listed: `site` (the site's index or links), `index` (the default index), `playset`
(a site playset), `other` (an index the user added: its address is not sent), `update`. No account token, machine id or index address is
sent, signed in or not; a failure is ignored. Settings → "Count plugin downloads on stellarismod.com" (`share_stats` in the store) or
`STL_NO_STATS` turns it off; a development build counts only with `STL_STATS=1`. The command line waits up to 3 s for a count to go out.

## Recordings (stellaris-ai recorder)

The stellaris-ai recorder plugin (id `stellaris-ai`) writes the player's own commands and event choices to `recordings\<date>_<time>.jsonl`
in its folder, one file a game session. Chat and messages are never recorded. `recordings::upload_finished` sends the finished ones to the
site, which keeps them in a private bucket (the site's `docs/RECORDINGS.md`):

- When it runs: the window at start and every 5 minutes after, `stl launch` while the game starts (waiting up to 10 s at the end), and
  `stl recordings` (at once, whatever the setting).
- Which files count as finished: while `stellaris.exe` runs, its session's file (the newest) and any written in the last 10 minutes are
  left for later.
- How a file is sent:
  - The launcher gzips it.
  - `POST /api/v1/recordings` with `{size, sha256, exe_timestamp, recorder_version}`. The size and SHA-256 are the gzip file's.
    `exe_timestamp` is the game build the file's header names.
  - The answer is a presigned `PUT` bound to that size and checksum, or `stored` when the site has the file already.
  - Then the launcher `PUT`s the file straight to R2 and calls `POST /api/v1/recordings/<id>/complete`.
- No account token or machine id is sent. The bucket's keys stay on the site's server.
- What was dealt with is kept in `recordings-sent.json`, by file, size and modification time, so nothing is sent twice. Files with a header
  and no records are not sent. A file with no recorder header is refused, and so is one over 64 MB compressed.
- Only files recorded in Stellaris 4.6.0 or later are sent (the header's build at least `0x6AF6BDEC`; builds only grow). Recorders before
  0.5.0 (Stellaris 4.5.3 and older) promised to keep recordings on the computer, so their files stay there (`kept`). A file of an older
  4.6 build still goes after the recorder has been updated for a newer one, and a file 0.1.16 kept for that reason is looked at again.
- A `503` or `429` (not taking recordings, or enough for today) ends the pass. A network failure is tried again on the next pass.

Settings → "Send stellaris-ai recorder recordings to stellarismod.com" (`share_recordings` in the store) or `STL_NO_RECORDINGS` turns it
off. A development build sends only with `STL_RECORDINGS=1`, and also takes a bucket on `http://127.0.0.1:` (a local stand-in).

## Crash reports

When the game crashes it writes `crashes\stellaris_<date>_<time>` in its data folder. The window looks for a new one at start and when the
game has closed, reads it on this computer (`stl_core::crashes`), says where the crash was and asks whether to send a report. **Nothing is
sent without a click on "Send".** The first time the launcher looks, the crashes already there count as old. Several new ones make one
question, about the newest. `crashes.json` keeps what became of each folder.

The report is a zip of:

| File | What |
|---|---|
| `report.json` | the time, game version and build, exception, verdict (`in_plugin`, `near_plugin`, `in_game`, `in_module`, `unknown`), stack places, plugins (version, loaded), the mods of the crash (Workshop number, version), the load order (`load_order_is_of_the_crash` is false when the mods were changed since), DLC switched off, Windows version, what the user wrote |
| `exception.txt`, `meta.yml`, `settings.txt`, `system.log` | the game's own (at most 64 KB each): the hardware, driver, DLC, launch arguments, graphics settings |
| `plugins/<id>/config/…`, `plugins/<id>/logs/…` | each loaded plugin's settings, and the last 64 KB of its logs when they are of the session that crashed |
| `error-end.log` | the last 256 KB of `error.log` |
| `minidump-small.dmp` | the dump cut down to threads, stacks, modules and 1 KB around each register's address |

It holds no save game, no environment and no heap. The names of the Windows user, the profile folder and the computer, folders below
`Users`, and the values of environment variables that look like secrets are blanked in every file, without changing any length. A name
shorter than four letters is blanked only below `Users`: elsewhere it would hit by chance.

Sending works as for recordings (`bucket::send`), with the endpoint `/crashes`:

1. `POST /api/v1/crashes` with `{size, sha256, exe_timestamp, game_version, launcher_version}`; `exe_timestamp` can be null (no dump). The
   largest zip is 32 MB; the usual one is about 50 KB.
2. `201 {"status":"upload","id","put_url","headers":[[name, value]]}`, or `200 {"status":"stored"}` when the site has the file.
3. `PUT` to the bucket, then `POST /api/v1/crashes/<id>/complete`, answered with `200`.

`404`, `503` and `429` mean the site takes no reports now: the window says so and keeps the zip in
`%APPDATA%\stellaris-launcher\crash-reports`. **The site does not have this endpoint yet.** Settings → "Ask to send a report after a crash"
(`ask_crash_reports` in the store) turns the question off. `stl crash [folder] [--out <folder>]` shows the same on the command line and
sends nothing.

## Testing

`STL_SITE=http://127.0.0.1:<port>` points the launcher at a local copy of the site. `APPDATA` set to a temporary folder keeps the playsets
and the account out of the real ones; `STL_PLUGINS_DIR` does the same for plugins.
