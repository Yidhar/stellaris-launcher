# DLL plugins (spec, schema 2)

> Writing a plugin? The developer handbook, [PLUGIN_HANDBOOK.md](PLUGIN_HANDBOOK.md) ([简体中文](PLUGIN_HANDBOOK.zh-CN.md)), walks through it end to end: a ten-minute
> start, the rules for the DLL (`DllMain`, threads, coexisting with other plugins), game-build compatibility, packaging, releases and updates,
> a checklist, a C++ template that is tested in the game, and a JSON Schema for the manifest. This page is the compact reference.

A plugin is a native Windows DLL that is loaded into `stellaris.exe` (hooks, tools, a bridge to something outside). The launcher keeps a list of
them, says which belong to which playset, checks that each was made for the installed game build, makes its settings files, lets the user edit
them, and loads the plugin when the game is up.

## Where a plugin lives

Every plugin has one folder, next to the game's own `mod` folder:

```
Documents\Paradox Interactive\Stellaris\
  mod\                         the game's mods (not ours)
  plugins\
    <id>\                      one folder per plugin, named by its id
      stl-plugin.json          the manifest (below)
      <id>.dll                 the DLL (any DLLs it needs sit beside it)
      config\                  the user's settings: the launcher's Plugins page lists and edits every file in here
        <name>.ini
      defaults\                the defaults the launcher makes config\ files from (read-only, replaced by an update)
        <name>.ini
      data\                    optional: the plugin's own read-only data
      logs\                    optional: where the plugin writes its logs
```

Rules for the plugin:

1. **Find your folder from your own module**, not from the working folder or the game folder: `GetModuleHandleExW(FROM_ADDRESS, <a function
   of yours>)` + `GetModuleFileNameW` gives `...\plugins\<id>\<dll>`; its parent is your folder. Everything you read is relative to it.
2. **Read settings from `config\`** (`<folder>\config\<name>.ini`). Never write settings into the game folder. If a file is missing, use built-in
   defaults (the launcher normally makes it from `defaults\` first, but a plugin loaded some other way must still start).
3. **Do not write into `defaults\`** or next to the DLL: an update replaces the folder except `config\` and `logs\`.
4. **Optional, recommended: reload settings while the game runs** (watch the file's modification time, or re-read on a hot key). The launcher's
   editor saves in place and says so; a plugin that only reads at start needs a game restart.
5. Logs go to `<folder>\logs\`, not `config\` (that folder is shown to the user as settings).
6. Text files are UTF-8 (a BOM is tolerated). Paths in them may use `{plugin_dir}` / `{config_dir}`, which the launcher fills in when it makes
   the file from a default with `"substitute": true`.

## The manifest: `stl-plugin.json`

```json
{
  "schema": 2,
  "id": "stellaris-live2d",
  "name": "Live2D portraits",
  "version": "0.2.0",
  "description": "Draws Live2D models into Stellaris' portraits (portrait mods declare them).",
  "dll": "stellaris_live2d.dll",
  "game": { "exe_timestamps": ["0x6AB5181D"] },
  "load": { "wait": "window", "delay_ms": 1500 },
  "config": [
    { "file": "stellaris_live2d.ini", "default": "defaults/stellaris_live2d.ini", "title": "Live2D", "substitute": true }
  ],
  "update": { "github": "Yidhar/stellaris-live2d", "asset": "stellaris-live2d-*.zip" },
  "homepage": "https://github.com/Yidhar/stellaris-live2d"
}
```

| Key | Meaning |
|---|---|
| `schema` | `2` |
| `id` | letters, digits, `-` `_` `.`; also the folder name; names the plugin in playsets and on the command line |
| `name`, `version`, `description` | for people |
| `dll` | the DLL, a path inside the plugin folder (no `..`, not absolute) |
| `game.exe_timestamps` | the PE timestamps of the `stellaris.exe` builds it was made for. A plugin that locates addresses in the exe is only loaded into a build it lists; with none listed the launcher does not check. `stl status` prints the installed build |
| `load.wait` | `window` (default): load when the game has a visible window; `none`: as soon as the process exists; `premain`: before the game starts (below). Any other value is taken as `window` |
| `load.delay_ms` | extra wait after that (ignored with `premain`) |
| `config[]` | the settings files: `file` (a name in `config/`, no sub-folders), `default` (a file in the plugin folder to make it from when missing), `title` (what the editor calls it), `substitute` (fill `{plugin_dir}`, `{config_dir}` in the default), `revision` (raised when old settings do harm: the user's file is backed up and replaced by the default, once). Files in `config/` that are not declared are edited too |
| `update.github` | `owner/repo` on GitHub. The launcher reads the repository's **latest release** (public API, no account), and offers it when its tag (`v0.3.0` or `0.3.0`) is a higher version than `version` |
| `update.asset` | the release asset to install, `*` as a wildcard (default `*.zip`). The zip holds the plugin folder (its files at the root, or in one folder). When the release also has `<asset>.sha256` (the hex digest first), the download must match it |
| `homepage` | a page for people; the Plugins page links it (the GitHub repository when this is empty) |
| `seed_files` | schema 1, deprecated: files written into the game folder. Kept working for old plugins; new ones use `config` |

## What the launcher does

- **Install** (`stl plugin install <folder>`, or the Plugins page): copies the folder to `plugins\<id>\`. Over an existing install it keeps the
  files of `config\` and `logs\`, then brings the settings files up to date with the new defaults (below). The new version is
  prepared in `plugins\.<id>.new\` and swapped in by renaming, so a failure leaves the installed plugin untouched. While the game runs it
  keeps the old DLL (the old folder waits as `.<id>.old` and is deleted once released); the new version loads at the next start.
- **Settings files** (on install and update, when the settings window opens, and before each launch): a missing file is made from its default; one
  whose manifest `revision` is higher than the one it was last replaced for goes to `config\backup\` and is replaced by the default, once; an ini
  file gets the keys it lacks, and values the user never changed follow a changed default. Values the user changed stay. What was synced last is kept in
  `%APPDATA%\stellaris-launcher\plugin-config\<id>.json`. See section 8.1 of the handbook.
- **From a plugin index** (`stl plugin search`, `stl plugin get <id>`, or the Plugins page's *Browse* tab): the launcher reads the
  `plugins.jsonl` files it subscribes to — by default github.com/Yidhar/stellaris-plugins; `stl plugin index --add/--remove/--reset`, or
  Settings, change the list. Each line names a zip in a release of the plugin's own repository and the zip's SHA-256; the launcher downloads
  it, insists on that SHA-256, checks that the zip is the plugin of that id, and installs it as above. A newer version in the index shows as
  an update. To list a plugin there, see that repository's README (a pull request adding one line, checked by its CI).
  The default index is read from its mirrors first, `https://plugins.stellarismod.com/index.json` and its copy for mainland China,
  `https://dl-cn.stellarismod.com/plugins/index.json` (asked at once; downloads try the mirror that answered first): the index repository's CI copies each
  zip there and signs the mirror's index with a key only it holds; the launcher uses it only when the signature verifies with the key built
  in, and otherwise reads GitHub's `plugins.jsonl`. Downloads try the mirror's copy, then the GitHub asset (`fallback`); both must match the
  SHA-256. Updates of installed plugins use the mirror's line too when it lists the plugin from the same repository.
- **Link** (`--link`, "Link a plugin under development"): uses the folder where it is (for development); its `config\` is in that folder.
- **Launch**: skips (and says why) a plugin that is not installed, whose DLL is missing, or that lists builds not including this one; makes
  missing settings files; starts the game; waits for its window and `delay_ms`; loads each plugin with `LoadLibraryW` in a remote thread. A
  plugin already in the process is not loaded twice. The launcher never calls `FreeLibrary` in the game.
- **Before the game starts** (`load.wait: "premain"`, launcher 0.1.15 and later; for allocator replacements and the like): with such
  a plugin enabled the game is started suspended, with `STL_EARLY_PLUGINS=<id>,<id>` in its environment; for each of them, in the
  playset's order, `LoadLibraryW` is queued on the game's main thread (`QueueUserAPC`, not a remote thread: one started this early
  crashed Stellaris 4.2 and later); the thread is resumed and loads them at the end of its start in ntdll, after the DLLs the exe
  imports and before the game's first instruction. The launcher waits up to 30 s for the thread to be through them and checks each
  module. Such a plugin is loaded then or not at all: a failure is reported and the game runs without it. Without such a plugin
  the game is started as before.
- **In-game notice** (Settings, on by default; `stl launch --no-notice` turns it off): after the plugins, the launcher loads its own
  `stl_notice.dll` into the game. From inside the game it looks for each plugin's module and says how many are loaded in a capsule at the
  game's top right for a few seconds (not their names — there may be many; an orange dot when not all are). While the game shows its title
  screen, hovering the bottom-right corner of the game window fades in a small button that opens a list of every installed plugin in the
  middle of the game: name, version, description, loaded / switched off / why not, and a switch for it in this playset. A switch takes effect
  at the next start: it goes into `%APPDATA%\stellaris-launcher\plugin-toggles.txt`, which the launcher takes into the playset (at its next
  start, or within a second when its window is open). Once a game is loaded (the game's `time.log` gets its `Recalc cached data` line) the
  button goes and the DLL unloads itself; going back to the title screen writes nothing, so the list is not there again until the next start.
  It draws its own windows (never activated) on its own thread and calls nothing of the game; they show only while the game is in front, and
  not at all in exclusive full screen (the launcher leaves it out then and says so in its log).
- **Updates**: the Plugins page checks every plugin that has `update` once per session (and on *Check for updates*); a newer release shows
  a badge and an *Update* button, which downloads the zip, checks its SHA-256, and installs it like any plugin folder (the user's `config\`
  is kept). While the game runs, the update takes effect at its next start. A linked plugin is not updated. `stl plugin update [<id>] [--check]` does the same.
- **Settings**: the gear button of a plugin opens its `config\` files as text, with *Save*, *Restore default* and *Open folder*.
- An earlier version kept plugins in `%APPDATA%\stellaris-launcher\plugins`; they are moved here once (that folder becomes
  `plugins.migrated`).

## How plugins get into the game: only the launcher

Plugins are loaded **only by the launcher's injection** (above). There is no proxy-DLL / stand-in loading (`d3dx9_43.dll` or any other library
the game looks for):

- A plugin package contains nothing for the game folder, and a plugin never writes into the game folder.
- A plugin does not load other plugins and does not install loaders.
- Starting the game from Steam or the Paradox Launcher starts it **without** plugins; that is intended. Use `stl launch` or the Play button.
- `DllMain` stays minimal (no waiting, no loading of libraries under the loader lock); start your work on a thread of your own, or from your
  first hook. The game is already running when you are loaded: hook what exists, and do not assume you saw its start-up.
- A `premain` plugin is the exception: its `DllMain` runs on the game's main thread before the game's first instruction and installs
  its hooks there itself (briefly; everything else on a thread). It must find its id in `STL_EARLY_PLUGINS`; when it does not (an
  older launcher took `premain` for `window`, or it was loaded by `stl inject`) it was loaded late and stays idle.

## Commands

```
stl plugins                            what is installed, and whether each fits the installed game build
stl plugin install <folder> [--link]   install (or link) a plugin
stl plugin info <id>                   manifest, folder, SHA-256 of the DLL
stl plugin update [<id>] [--check]     newer GitHub releases, installed unless --check
stl plugin enable|disable <id>         in the active playset
stl plugin remove <id>
stl launch                             writes dlc_load.json, starts the game, loads the active playset's enabled plugins
stl inject <dll> [--pid N]             load any DLL into the running game by hand
```
