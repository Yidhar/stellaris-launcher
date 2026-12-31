//! `stl`: the command line of the Stellaris launcher.

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use stl_core::game::Game;
use stl_core::mods::{self, Mod};
use stl_core::store::{Playset, Store};
use stl_core::{launch, official, pe, plugins, process};

mod site_cmd;

#[derive(Parser)]
#[command(name = "stl", version, about = "Stellaris launcher: playsets, mods and DLL plugins, and the game started without the Paradox Launcher")]
struct Cli {
    /// the folder of stellaris.exe (found in the Steam libraries by default)
    #[arg(long, global = true)]
    game: Option<PathBuf>,
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// the game, the active playset, the plugins
    Status,
    /// what is wrong with a playset's mods, and what they override (files, and definitions by the game's rule for each folder)
    Check {
        /// the playset (name or start of its id); the active one by default
        #[arg(long, short)]
        playset: Option<String>,
        /// list every overlap of this mod (name or descriptor id)
        #[arg(long = "mod")]
        of_mod: Option<String>,
        /// how many overlaps to list per kind
        #[arg(long, default_value_t = 15)]
        limit: usize,
    },
    /// put a playset's mods in an order where each comes after what it needs and what it patches (shows the change; --apply saves it)
    Sort {
        #[arg(long, short)]
        playset: Option<String>,
        #[arg(long)]
        apply: bool,
    },
    /// the mods the game can load (the descriptors in the mod folder)
    Mods {
        /// also list the ones with a problem
        #[arg(long)]
        all: bool,
        /// say for each whether it keeps Ironman (changes nothing the game checksums)
        #[arg(long)]
        ironman: bool,
    },
    /// make a new local mod, or upload one to the Steam Workshop
    Mod {
        #[command(subcommand)]
        command: ModCmd,
    },
    /// start the Steam API, say which game and account it sees, stop it (changes nothing)
    WorkshopCheck,
    /// what Steam's client says about a Workshop item (the owner sees private items too); changes nothing
    WorkshopItem { id: u64 },
    /// update the launcher itself from its GitHub releases (the window must be closed; the new files replace the ones next to stl.exe)
    SelfUpdate {
        /// only say whether there is a newer version
        #[arg(long)]
        check: bool,
    },
    /// list the playsets
    Playsets,
    /// work with a playset
    Playset {
        #[command(subcommand)]
        command: PlaysetCmd,
    },
    /// copy the playsets of the official Paradox Launcher into ours (its database is only read)
    ImportOfficial {
        /// only this playset (by name)
        #[arg(long)]
        name: Option<String>,
        /// replace a playset of ours that has the same name
        #[arg(long)]
        replace: bool,
    },
    /// the installed DLC and whether the active playset switches it off
    Dlc {
        #[command(subcommand)]
        command: Option<DlcCmd>,
    },
    /// the news cards of the official launcher's home page (a public feed)
    News {
        /// fetch the feed again
        #[arg(long)]
        refresh: bool,
    },
    /// DLL plugins
    Plugins,
    /// send the stellaris-ai recorder's finished recordings to stellarismod.com now (done in the background on every launch too)
    Recordings,
    /// what the game's last crash was (or that of a crash folder), and the report the window would offer to send; nothing is sent
    Crash {
        folder: Option<std::path::PathBuf>,
        /// write the report's files into this folder
        #[arg(long)]
        out: Option<std::path::PathBuf>,
    },
    Plugin {
        #[command(subcommand)]
        command: PluginCmd,
    },
    /// write dlc_load.json from a playset, start the game and load its plugins
    Launch {
        /// the playset (name or start of its id); the active one by default
        #[arg(long, short)]
        playset: Option<String>,
        /// do not load DLL plugins
        #[arg(long)]
        no_plugins: bool,
        /// do not show in the game which DLL plugins loaded
        #[arg(long)]
        no_notice: bool,
        /// continue the last save (the launcher's "continue")
        #[arg(long = "continue")]
        continue_last: bool,
        /// the alternative executable of the game (0 = Cross-Store Multiplayer)
        #[arg(long)]
        alt: Option<usize>,
        /// say what would happen, change nothing
        #[arg(long)]
        dry_run: bool,
        /// start even if the game is running
        #[arg(long)]
        force: bool,
        /// seconds to wait for the game's window before giving up on plugins
        #[arg(long, default_value_t = 180)]
        timeout: u64,
        /// more arguments for the game (after --)
        #[arg(last = true)]
        args: Vec<String>,
    },
    /// close the game
    Stop,
    /// do what an stl:// link of stellarismod.com says (it is shown and asked first, unless --yes)
    Open {
        link: String,
        #[arg(long)]
        yes: bool,
    },
    /// make a playset from stellarismod.com: its export URL (--url), or the playset a link carries (--data); gets what it lacks
    Import {
        #[arg(long)]
        url: Option<String>,
        #[arg(long)]
        data: Option<String>,
        /// only make the playset
        #[arg(long)]
        no_download: bool,
        #[arg(long)]
        yes: bool,
    },
    /// sign in with a stellarismod.com account: allow the launcher on the page it opens (--code: a sign-in the site allowed already)
    Login {
        #[arg(long)]
        code: Option<String>,
    },
    /// sign out of stellarismod.com (the site removes the launcher's token)
    Logout,
    /// the stellarismod.com account the launcher is signed in with
    Account,
    /// create the stellarismod.com wiki entry of a mod published to the Steam Workshop (signed in)
    WikiEntry {
        /// the mod (name or descriptor id)
        r#mod: String,
        /// its Workshop item (its descriptor's remote_file_id by default)
        #[arg(long)]
        workshop: Option<u64>,
        /// one of the site's categories (the one its tags suggest by default)
        #[arg(long)]
        category: Option<String>,
        /// do not read the mod's files for its wiki pages (technologies, events, …) and their icons
        #[arg(long)]
        no_parse: bool,
        /// the mod is someone else's
        #[arg(long)]
        not_author: bool,
        #[arg(long)]
        yes: bool,
    },
    /// load a DLL into the running game by hand
    Inject {
        dll: PathBuf,
        #[arg(long)]
        pid: Option<u32>,
    },
}

#[derive(Subcommand)]
enum PlaysetCmd {
    /// show a playset (the active one by default)
    Show { name: Option<String> },
    /// make a new, empty playset
    New { name: String },
    /// make a playset the active one
    Use { name: String },
    /// delete a playset
    Remove { name: String },
    /// give a playset another name
    Rename { name: String, new_name: String },
    /// make a playset from a JSON file of the official launcher, subscribe to the Workshop mods missing here and download them
    Import {
        file: PathBuf,
        /// only make the playset
        #[arg(long)]
        no_download: bool,
    },
    /// write a playset as a JSON file the official launcher and this one import (local mods are left out)
    Export {
        /// the playset; the active one by default
        name: Option<String>,
        /// the file; printed when not given
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// add mods to the end of the active playset (by name or descriptor)
    Add { mods: Vec<String> },
    /// take mods out of the active playset
    Rm { mods: Vec<String> },
    Enable { mods: Vec<String> },
    Disable { mods: Vec<String> },
    /// move a mod to a position (1 = loaded first)
    Move { r#mod: String, position: usize },
}

#[derive(Subcommand)]
enum ModCmd {
    /// make a mod folder with its descriptors in the mod folder
    New {
        name: String,
        #[arg(long, default_value = "1.0.0")]
        version: String,
        /// comma-separated Workshop tags (Gameplay, Graphics, …)
        #[arg(long, default_value = "")]
        tags: String,
    },
    /// upload a local mod to the Steam Workshop (a new item is private until you change it on its page)
    Upload {
        /// the mod's name or descriptor id
        name: String,
        /// public, friends, private or unlisted (default: private for a new item, unchanged for an update)
        #[arg(long)]
        visibility: Option<String>,
        /// the change note shown on the item's page
        #[arg(long, default_value = "")]
        note: String,
        /// really upload (without it, only say what would be sent)
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
enum DlcCmd {
    /// switch DLC on in the active playset (by name)
    Enable { names: Vec<String> },
    /// switch DLC off in the active playset
    Disable { names: Vec<String> },
}

#[derive(Subcommand)]
enum PluginCmd {
    /// install from a folder with stl-plugin.json (copied; --link keeps it where it is), or a plugin stellarismod.com hosts by its id
    Install {
        /// a folder, or a plugin id of stellarismod.com
        dir: PathBuf,
        #[arg(long)]
        link: bool,
        /// (a plugin of the site) this release instead of the current one
        #[arg(long)]
        version: Option<String>,
        /// (a plugin of the site) the SHA-256 its zip must have
        #[arg(long)]
        sha256: Option<String>,
        #[arg(long)]
        yes: bool,
    },
    Remove { id: String },
    /// details of an installed plugin
    Info { id: String },
    /// check GitHub for newer releases (of one plugin, or all), and install them unless --check
    Update {
        id: Option<String>,
        #[arg(long)]
        check: bool,
    },
    /// load the plugin in the active playset
    Enable { id: String },
    Disable { id: String },
    /// the plugins of the plugin indexes (whose names or descriptions hold QUERY), and which are installed
    Search { query: Option<String> },
    /// install (or update) a plugin from a plugin index
    Get { id: String },
    /// the plugin indexes read (plugins.jsonl URLs): list them, or --add / --remove one, or --reset to the default
    Index {
        #[arg(long)]
        add: Option<String>,
        #[arg(long)]
        remove: Option<String>,
        #[arg(long)]
        reset: bool,
    },
}

fn open_game(cli: &Cli, store: &Store) -> Result<Game> {
    let explicit = cli.game.clone().or_else(|| store.game_dir.as_ref().map(PathBuf::from));
    Game::open(explicit.as_deref())
}

/// A mod of the mod folder by exact descriptor id, or by a name that is found in only one.
fn pick_mod<'a>(known: &'a [Mod], what: &str) -> Result<&'a Mod> {
    if let Some(m) = known.iter().find(|m| m.id.eq_ignore_ascii_case(what) || m.id.eq_ignore_ascii_case(&format!("mod/{what}"))) {
        return Ok(m);
    }
    let w = what.to_lowercase();
    let exact: Vec<&Mod> = known.iter().filter(|m| m.name.to_lowercase() == w).collect();
    let hits: Vec<&Mod> = if exact.len() == 1 { exact } else { known.iter().filter(|m| m.name.to_lowercase().contains(&w)).collect() };
    match hits.len() {
        1 => Ok(hits[0]),
        0 => bail!("no mod matches {what:?} (stl mods)"),
        n => bail!("{n} mods match {what:?}: {}", hits.iter().take(6).map(|m| format!("{} [{}]", m.name, m.id)).collect::<Vec<_>>().join("; ")),
    }
}

fn mod_label(known: &[Mod], id: &str) -> String {
    match known.iter().find(|m| m.id == id) {
        Some(m) => {
            let mut s = m.name.clone();
            if let Some(p) = &m.problem {
                s.push_str(&format!("  !! {p}"));
            }
            s
        }
        None => format!("{id}  !! not in the mod folder"),
    }
}

fn print_playset(known: &[Mod], p: &Playset, active: bool) {
    println!("{}{}  ({} mods, {} enabled; id {})", p.name, if active { "  [active]" } else { "" }, p.mods.len(), p.mods.iter().filter(|m| m.enabled).count(), p.id);
    for (i, m) in p.mods.iter().enumerate() {
        println!("  {:>3} [{}] {}", i + 1, if m.enabled { 'x' } else { ' ' }, mod_label(known, &m.id));
    }
    for pl in &p.plugins {
        println!("  plugin [{}] {}", if pl.enabled { 'x' } else { ' ' }, pl.id);
    }
}

fn main() {
    let r = run();
    // an install's anonymous download count (stl_core::site) is sent on a thread: give it a moment before the process ends
    stl_core::site::flush_counts(std::time::Duration::from_secs(3));
    if let Err(e) = r {
        eprintln!("stl: {e:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let cli = Cli::parse();
    let mut store = Store::load()?;
    match &cli.command {
        Cmd::Status => {
            let game = open_game(&cli, &store)?;
            println!("game        {} ({})", game.settings.version, game.dir.display());
            println!("exe build   {:#010X} ({})", game.exe_timestamp, pe::describe(game.exe_timestamp));
            println!("data folder {}", game.data_dir.display());
            let running = process::find_processes("stellaris.exe");
            println!("running     {}", if running.is_empty() { "no".to_string() } else { format!("yes (pid {})", running.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(", ")) });
            match official::find_database(&game.data_dir) {
                Some(db) => println!("official    {}", db.file_name().unwrap().to_string_lossy()),
                None => println!("official    no launcher database found"),
            }
            let known = mods::scan(&game.data_dir);
            let p = store.active_playset();
            let (ids, skipped, _) = launch::resolve_mods(&game, p);
            println!("mods        {} descriptors in the mod folder, {} with a problem", known.len(), known.iter().filter(|m| m.problem.is_some()).count());
            println!("playset     {} ({} mods enabled, {} would load, {} left out)", p.name, p.enabled_mods().len(), ids.len(), skipped.len());
            let (installed, problems) = plugins::list()?;
            println!("plugins     {} installed", installed.len());
            for pl in &installed {
                let state = p.plugins.iter().find(|x| x.id == pl.manifest.id).map(|x| if x.enabled { "on" } else { "off" }).unwrap_or("off");
                let compat = match pl.compat(&game) {
                    plugins::Compat::Ok => "build ok".to_string(),
                    plugins::Compat::Unchecked => "build not declared".to_string(),
                    plugins::Compat::Mismatch { declared, .. } => format!("made for {}", declared.iter().map(|d| format!("{d:#010X}")).collect::<Vec<_>>().join("/")),
                    plugins::Compat::MissingDll(_) => "DLL missing".to_string(),
                };
                println!("  {:<24} {:<4} {:<8} {}{}", pl.manifest.id, state, pl.manifest.version, compat, if pl.linked { "  (linked)" } else { "" });
            }
            for pr in problems {
                println!("  ! {pr}");
            }
        }
        Cmd::Mods { all, ironman } => {
            let game = open_game(&cli, &store)?;
            for (id, what) in mods::sync_workshop(&game.data_dir) {
                println!("{} {id}", if what == mods::Synced::Added { "+" } else { "~" });
            }
            let known = mods::scan(&game.data_dir);
            if *ironman {
                let rules = stl_core::ironman::rules(&game.dir);
                let t0 = std::time::Instant::now();
                let (mut ok, mut no) = (0, 0);
                for m in &known {
                    let r = stl_core::ironman::affects_checksum(m, &rules);
                    match r {
                        Some(false) => ok += 1,
                        Some(true) => no += 1,
                        None => {}
                    }
                    println!("{:<10} {}", match r { Some(false) => "ironman", Some(true) => "checksum", None => "?" }, m.name);
                }
                println!("{ok} keep Ironman, {no} change the checksum ({} ms)", t0.elapsed().as_millis());
                return Ok(());
            }
            let active = store.active_playset();
            let mut shown = 0;
            for m in &known {
                if m.problem.is_some() && !*all {
                    continue;
                }
                shown += 1;
                let flag = active.mods.iter().find(|x| x.id == m.id).map(|x| if x.enabled { '*' } else { '-' }).unwrap_or(' ');
                let kind = match m.kind {
                    mods::Kind::Workshop => 'W',
                    mods::Kind::ParadoxMods => 'P',
                    mods::Kind::Local => 'L',
                };
                let compat = match &m.supported_version {
                    Some(sv) if mods::supports(sv, game.version()) => "",
                    Some(sv) => &format!("  (for {sv})"),
                    None => "",
                };
                println!("{flag} {kind} {:<48} {:<10}{}{}", m.name, m.version.as_deref().unwrap_or(""), compat, m.problem.as_ref().map(|p| format!("  !! {p}")).unwrap_or_default());
            }
            println!("{shown} shown of {} ({} have a problem{}); * enabled in the active playset, - listed but off", known.len(), known.iter().filter(|m| m.problem.is_some()).count(), if *all { "" } else { ", hidden: --all" });
        }
        Cmd::Playsets => {
            let game = open_game(&cli, &store).ok();
            let known = game.map(|g| mods::scan(&g.data_dir)).unwrap_or_default();
            let _ = known;
            for (i, p) in store.playsets.iter().enumerate() {
                println!("{} {:<28} {:>3} mods ({} on), {} plugin(s)  id {}", if i == store.active_index() { "*" } else { " " }, p.name, p.mods.len(), p.mods.iter().filter(|m| m.enabled).count(), p.plugins.iter().filter(|x| x.enabled).count(), p.id);
            }
        }
        Cmd::Playset { command } => {
            let game = open_game(&cli, &store);
            let known = game.as_ref().map(|g| mods::scan(&g.data_dir)).unwrap_or_default();
            match command {
                PlaysetCmd::Show { name } => {
                    let i = match name {
                        Some(n) => store.find(n).with_context(|| format!("no playset called {n}"))?,
                        None => store.active_index(),
                    };
                    print_playset(&known, &store.playsets[i], i == store.active_index());
                }
                PlaysetCmd::New { name } => {
                    let i = store.add_playset(name)?;
                    store.save()?;
                    println!("created {} (id {}); `stl playset use {name}` makes it active", name, store.playsets[i].id);
                }
                PlaysetCmd::Use { name } => {
                    let i = store.find(name).with_context(|| format!("no playset called {name}"))?;
                    store.set_active(i);
                    store.save()?;
                    println!("active playset: {}", store.playsets[i].name);
                }
                PlaysetCmd::Remove { name } => {
                    let i = store.find(name).with_context(|| format!("no playset called {name}"))?;
                    let n = store.playsets[i].name.clone();
                    store.remove_playset(i)?;
                    store.save()?;
                    println!("removed {n}");
                }
                PlaysetCmd::Import { file, no_download } => {
                    use stl_core::import;
                    let g = game.as_ref().map_err(|e| anyhow::anyhow!("{e:#}"))?;
                    let text = std::fs::read(file).with_context(|| format!("cannot read {}", file.display()))?;
                    let shared = import::parse_shared(&String::from_utf8_lossy(&text), &g.settings.game_id)?;
                    site_cmd::import_playset(&mut store, g, &shared, None, *no_download)?;
                }
                PlaysetCmd::Export { name, out } => {
                    let g = game.as_ref().map_err(|e| anyhow::anyhow!("{e:#}"))?;
                    let i = match name {
                        Some(n) => store.find(n).with_context(|| format!("no playset called {n}"))?,
                        None => store.active_index(),
                    };
                    let (text, local) = stl_core::import::export_shared(&store.playsets[i], &known, &g.settings.game_id);
                    match out {
                        Some(f) => {
                            std::fs::write(f, text).with_context(|| format!("cannot write {}", f.display()))?;
                            println!("wrote {}", f.display());
                        }
                        None => println!("{text}"),
                    }
                    for n in local {
                        eprintln!("left out, a local mod: {n}");
                    }
                }
                PlaysetCmd::Rename { name, new_name } => {
                    let i = store.find(name).with_context(|| format!("no playset called {name}"))?;
                    let old = store.playsets[i].name.clone();
                    store.rename_playset(i, new_name)?;
                    store.save()?;
                    println!("renamed {old} to {}", store.playsets[i].name);
                }
                PlaysetCmd::Add { mods: names } | PlaysetCmd::Rm { mods: names } | PlaysetCmd::Enable { mods: names } | PlaysetCmd::Disable { mods: names } => {
                    let idx = store.active_index();
                    for n in names {
                        let m = pick_mod(&known, n)?.clone();
                        let p = &mut store.playsets[idx];
                        match command {
                            PlaysetCmd::Add { .. } => {
                                if p.mod_pos(&m.id).is_none() {
                                    p.set_mod(&m.id, true);
                                    println!("added {}", m.name);
                                } else {
                                    println!("{} is already in the playset", m.name);
                                }
                            }
                            PlaysetCmd::Rm { .. } => {
                                println!("{} {}", if p.remove_mod(&m.id) { "removed" } else { "was not in the playset:" }, m.name);
                            }
                            PlaysetCmd::Enable { .. } => {
                                p.set_mod(&m.id, true);
                                println!("enabled {}", m.name);
                            }
                            _ => {
                                p.set_mod(&m.id, false);
                                println!("disabled {}", m.name);
                            }
                        }
                    }
                    store.save()?;
                }
                PlaysetCmd::Move { r#mod: what, position } => {
                    let m = pick_mod(&known, what)?.clone();
                    let idx = store.active_index();
                    if !store.playsets[idx].move_mod(&m.id, position.saturating_sub(1)) {
                        bail!("{} is not in the playset", m.name);
                    }
                    store.save()?;
                    println!("{} is now number {}", m.name, store.playsets[idx].mod_pos(&m.id).unwrap() + 1);
                }
            }
        }
        Cmd::ImportOfficial { name, replace } => {
            let game = open_game(&cli, &store)?;
            let db = official::find_database(&game.data_dir).context("no launcher-v2*.sqlite in the game data folder: the official launcher has not been used here")?;
            let sets = official::read_playsets(&db)?;
            let known = mods::scan(&game.data_dir);
            for o in stl_core::import::import_official(&mut store, &known, &sets, name.as_deref(), *replace)? {
                if o.skipped {
                    println!("skipped {} (we have one with that name; --replace)", o.name);
                } else {
                    println!(
                        "imported {} ({} mods, {} enabled, {} without a descriptor in the mod folder){}",
                        o.name,
                        o.mods,
                        o.enabled,
                        o.missing,
                        if o.was_active { "  [was active in the official launcher]" } else { "" }
                    );
                }
            }
            store.save()?;
        }
        Cmd::Dlc { command } => {
            let game = open_game(&cli, &store)?;
            let all = stl_core::dlc::scan(&game.dir);
            let current = stl_core::dlcload::disabled_dlcs_of(&stl_core::dlcload::read(&game.dlc_load_path())?.1);
            if let Some(c) = command {
                let (names, on) = match c {
                    DlcCmd::Enable { names } => (names, true),
                    DlcCmd::Disable { names } => (names, false),
                };
                let idx = store.active_index();
                for n in names {
                    let w = n.to_lowercase();
                    let hits: Vec<_> = all.iter().filter(|d| d.name.to_lowercase().contains(&w) || d.id.to_lowercase().contains(&w)).collect();
                    match hits.len() {
                        0 => bail!("no DLC matches {n:?} (stl dlc)"),
                        1 => {
                            store.playsets[idx].set_dlc_enabled(&hits[0].id, on, &current);
                            println!("{} {}", if on { "enabled" } else { "disabled" }, hits[0].name);
                        }
                        k => bail!("{k} DLC match {n:?}: {}", hits.iter().take(6).map(|d| d.name.as_str()).collect::<Vec<_>>().join("; ")),
                    }
                }
                store.save()?;
            } else {
                let p = store.active_playset();
                let off = p.disabled_dlcs_or(&current);
                for d in &all {
                    println!("[{}] {:<44} {}", if off.contains(&d.id) { ' ' } else { 'x' }, d.name, d.category);
                }
                println!("{} installed, {} switched off in the playset {}{}", all.len(), all.iter().filter(|d| off.contains(&d.id)).count(), p.name, if p.disabled_dlcs.is_none() { " (it has no list of its own: dlc_load.json's is used)" } else { "" });
            }
        }
        Cmd::Mod { command } => {
            let game = open_game(&cli, &store)?;
            match command {
                ModCmd::New { name, version, tags } => {
                    let compat = &game.settings.mods_compatibility_version;
                    let new = stl_core::modmake::NewMod {
                        name: name.clone(),
                        version: version.clone(),
                        supported_version: format!("v{compat}.*"),
                        tags: tags.split(',').map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect(),
                    };
                    let m = stl_core::modmake::create(&game.data_dir, &new)?;
                    println!("made {} ({})\n  content: {}", m.name, m.id, m.path.as_ref().map(|p| p.display().to_string()).unwrap_or_default());
                }
                ModCmd::Upload { name, visibility, note, yes } => {
                    let known = mods::scan(&game.data_dir);
                    let m = pick_mod(&known, name)?.clone();
                    if m.kind != mods::Kind::Local {
                        bail!("{} is not a local mod (only mods you made can be uploaded)", m.name);
                    }
                    let content = m.path.clone().with_context(|| format!("{} has no content folder (path=)", m.name))?;
                    let visibility = match visibility {
                        Some(v) => Some(stl_core::workshop::Visibility::parse(v).with_context(|| format!("unknown visibility {v:?}"))?),
                        None => None,
                    };
                    let preview = mods::own_thumbnail(&m);
                    let existing = m.remote_file_id.as_deref().and_then(|v| v.parse::<u64>().ok());
                    // an upload that did not finish had made an item: that one is updated rather than making another
                    let existing = existing.or_else(|| stl_core::uploadcheck::journal_pending(&m.id).and_then(|j| j.item));
                    let up = stl_core::workshop::Upload {
                        title: m.name.clone(),
                        description: String::new(),
                        content: content.clone(),
                        preview: preview.clone(),
                        tags: m.tags.clone(),
                        visibility,
                        change_note: note.clone(),
                        existing,
                    };
                    use stl_core::uploadcheck as uc;
                    println!("{} {} to the Steam Workshop", if existing.is_some() { "update" } else { "new item" }, m.name);
                    println!("  content: {}\n  preview: {}\n  tags: {}", content.display(), preview.as_ref().map(|p| p.display().to_string()).unwrap_or("(none)".into()), m.tags.join(", "));
                    if let Some(id) = existing {
                        println!("  item: {}", stl_core::workshop::item_url(id));
                    }
                    // the checks: on the disk, then with Steam
                    let rules = uc::Rules::with(&store.upload_ignore, &store.upload_builtin_off);
                    let mut pre = uc::local(&m, &up, None, &rules);
                    uc::remote(&game.dir, &mut pre, existing);
                    let mut found = pre.findings.clone();
                    found.sort_by(|a, b| b.level.cmp(&a.level));
                    println!("checks:");
                    for f in &found {
                        let tag = match f.level {
                            uc::Level::Error => "ERROR  ",
                            uc::Level::Warning => "warning",
                            uc::Level::Info => "info   ",
                        };
                        println!("  {tag} {}", uc::finding_text(f));
                    }
                    if pre.blocked() {
                        bail!("not uploaded: fix the errors above first");
                    }
                    if !*yes {
                        println!("nothing sent; add --yes to upload");
                        return Ok(());
                    }
                    // what should not be sent (.git, source art…) stays out: a clean copy goes up instead of the folder
                    let mut up = up;
                    // a contributor cannot change the cover: it is not sent
                    if pre.contributor() {
                        up.preview = None;
                    }
                    let copy = if pre.excluded.is_empty() { None } else { Some(uc::clean_copy(&content, &rules)?) };
                    if let Some(c) = &copy {
                        up.content = c.clone();
                    }
                    let mut last = String::new();
                    uc::journal_start(&m.id, up.existing);
                    let result = stl_core::workshop::upload(
                        &game.dir,
                        &up,
                        &mut |id| {
                            uc::journal_created(&m.id, id);
                            stl_core::modmake::set_remote_file_id(&m, id)?;
                            if let Some(c) = &copy {
                                let _ = std::fs::copy(content.join("descriptor.mod"), c.join("descriptor.mod"));
                            }
                            Ok(())
                        },
                        &mut |stage, done, total| {
                            let line = match stage {
                                stl_core::workshop::Stage::Uploading(_) if total > 0 => format!("{stage:?} {}%", done * 100 / total),
                                _ => format!("{stage:?}"),
                            };
                            if line != last {
                                println!("  {line}");
                                last = line;
                            }
                        },
                    );
                    if let Some(c) = &copy {
                        uc::remove_clean_copy(c);
                    }
                    let outcome = match result {
                        Ok(o) => {
                            uc::journal_finish(&m.id);
                            for f in uc::verify(&up, &o) {
                                println!("  {}", uc::finding_text(&f));
                            }
                            o
                        }
                        Err(e) => {
                            let msg = format!("{e:#}");
                            let err = e.downcast_ref::<stl_core::workshop::UploadError>().cloned();
                            if let Some(err) = &err {
                                let x = uc::explain(err, Some(&pre));
                                eprintln!("{} {}", uc::line_text(&x.headline), uc::line_text(&x.meaning));
                                for c in &x.causes {
                                    eprintln!("  likely: {}", uc::line_text(c));
                                }
                                for f in &x.fixes {
                                    eprintln!("  to do:  {}", uc::line_text(f));
                                }
                                if let Some(l) = &x.link {
                                    eprintln!("  {l}");
                                }
                            }
                            // the whole story in a file, to send to whoever helps
                            let report = uc::report(&m, &up, Some(&pre), Some((&msg, err.as_ref())), None, game.version());
                            let dir = stl_core::paths::app_data_dir()?.join("logs");
                            std::fs::create_dir_all(&dir)?;
                            let file = dir.join(format!("upload-{}.txt", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)));
                            std::fs::write(&file, &report)?;
                            eprintln!("diagnostic report: {}", file.display());
                            bail!("{msg}");
                        }
                    };
                    println!("{} {}", if outcome.created { "created" } else { "updated" }, stl_core::workshop::item_url(outcome.id));
                    if outcome.needs_agreement {
                        println!("the Workshop agreement is not accepted yet: the item stays hidden until you accept it on its page");
                    }
                }
            }
        }
        Cmd::Check { playset, of_mod, limit } => {
            use stl_core::conflicts as cf;
            let game = open_game(&cli, &store)?;
            let idx = match playset {
                Some(p) => store.find(p).with_context(|| format!("no playset {p}"))?,
                None => store.active_index(),
            };
            let installed = mods::scan(&game.data_dir);
            let (list, missing) = cf::playset_mods(&store.playsets[idx], &installed);
            println!("{}: {} mods on, reading…", store.playsets[idx].name, list.len());
            let input = cf::Input { game_dir: &game.dir, game_version: game.version(), mods: list.clone(), installed: &installed, missing };
            let r = cf::analyze(&input, &|_| {});
            println!("{} files, {} definitions read in {:.1} s", r.files_scanned, r.definitions_read, r.millis as f64 / 1000.0);
            let name = |src: usize| r.sources.get(src).cloned().unwrap_or_default();
            println!("\nproblems ({}):", r.issues.len());
            for i in &r.issues {
                let who = i.mod_index.map(|m| format!("{}: ", list[m].name)).unwrap_or_default();
                println!("  [{:?}] {who}{}", i.severity, cf::describe(i));
            }
            let focus = match of_mod {
                Some(q) => Some(list.iter().position(|m| m.id == *q || m.name.to_lowercase().contains(&q.to_lowercase())).with_context(|| format!("{q} is not on in this playset"))?),
                None => None,
            };
            let real_files: Vec<_> = r.files.iter().filter(|f| !f.intended && focus.map_or(true, |m| f.sources.contains(&(m + 1)))).collect();
            let real_keys: Vec<_> = r.keys.iter().filter(|k| k.severity > cf::Severity::Info && focus.map_or(true, |m| k.defs.iter().any(|d| d.source == m + 1))).collect();
            let shown = if focus.is_some() { usize::MAX } else { *limit };
            println!("\nfiles several mods have, not as a patch ({} of {}):", real_files.len(), r.files.len());
            for f in real_files.iter().take(shown) {
                let who: Vec<String> = f.sources.iter().filter(|&&s| s > 0).map(|&s| name(s)).collect();
                println!("  {}  →  {} (of {})", f.path, who.last().cloned().unwrap_or_default(), who.join(", "));
            }
            println!("\ndefinitions several mods have ({} of {}):", real_keys.len(), r.keys.len());
            for k in real_keys.iter().take(shown) {
                let who: Vec<String> = k.defs.iter().map(|d| format!("{} ({}:{})", name(d.source), d.file.rsplit('/').next().unwrap_or(""), d.line)).collect();
                let win = k.winner.map(|w| name(k.defs[w].source)).unwrap_or_else(|| "all kept".into());
                println!("  [{:?}] {}: {} [{:?}]  →  {}  of {}", k.severity, k.folder, k.key, k.rule, win, who.join(", "));
            }
            if let Some(m) = focus {
                let ine = &r.per_mod[m].ineffective;
                let mut by: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
                for (folder, _, mine, game) in ine {
                    *by.entry(format!("{folder}  [{}  vs game {}]", mine.rsplit('/').next().unwrap_or(""), game.rsplit('/').next().unwrap_or(""))).or_default() += 1;
                }
                println!("\nits definitions the game's own beat ({}), by folder and files:", ine.len());
                for (k, n) in by {
                    println!("  {n:>4}  {k}");
                }
            }
            println!("\nper mod (overrides others / overridden / game files replaced / game definitions overridden):");
            for (i, m) in list.iter().enumerate() {
                let s = &r.per_mod[i];
                if s.wins + s.loses + s.replaces_vanilla_files + s.overrides_vanilla_keys == 0 {
                    continue;
                }
                let patches: Vec<String> = s.patches.iter().map(|&t| list[t].name.clone()).collect();
                let p = if patches.is_empty() { String::new() } else { format!("  patches: {}", patches.join(", ")) };
                println!("  {:>5} {:>5} {:>5} {:>5}  {}{p}", s.wins, s.loses, s.replaces_vanilla_files, s.overrides_vanilla_keys, m.name);
            }
        }
        Cmd::Sort { playset, apply } => {
            use stl_core::conflicts as cf;
            let game = open_game(&cli, &store)?;
            let idx = match playset {
                Some(p) => store.find(p).with_context(|| format!("no playset {p}"))?,
                None => store.active_index(),
            };
            let installed = mods::scan(&game.data_dir);
            let (list, missing) = cf::playset_mods(&store.playsets[idx], &installed);
            let input = cf::Input { game_dir: &game.dir, game_version: game.version(), mods: list.clone(), installed: &installed, missing };
            let r = cf::analyze(&input, &|_| {});
            let plan = cf::suggest_order(&list, &r);
            for (a, b, why) in &plan.edges {
                println!("  {:?}: \"{}\" before \"{}\"", why, list[*a].name, list[*b].name);
            }
            if !plan.cycle.is_empty() {
                let names: Vec<&str> = plan.cycle.iter().map(|&i| list[i].name.as_str()).collect();
                println!("these need each other, left as they are: {}", names.join(", "));
            }
            if !plan.changes() {
                println!("the order is fine");
                return Ok(());
            }
            for (to, &from) in plan.order.iter().enumerate() {
                if to != from {
                    println!("  {:>3} → {:>3}  {}", from + 1, to + 1, list[from].name);
                }
            }
            if *apply {
                let ids: Vec<String> = plan.order.iter().map(|&i| list[i].id.clone()).collect();
                cf::apply_order(&mut store.playsets[idx], &ids);
                store.save()?;
                println!("saved");
            } else {
                println!("(--apply to save it)");
            }
        }
        Cmd::SelfUpdate { check } => {
            use stl_core::selfupdate as su;
            stl_core::selfupdate::cleanup();
            println!("stellaris-launcher {} (releases: {}, else github.com/{})", su::current_version(), { let m = su::mirrors(); if m.is_empty() { "no mirror".to_string() } else { m.join(", ") } }, su::repo());
            let staged = match su::staged() {
                Some(s) => s,
                None => match su::check()? {
                    None => {
                        println!("up to date");
                        return Ok(());
                    }
                    Some(a) => {
                        println!("newer: {} ({})", a.release.version, a.zip.0);
                        if *check {
                            return Ok(());
                        }
                        println!("downloading and checking {} …", a.zip.0);
                        su::stage(&a)?
                    }
                },
            };
            if *check {
                println!("{} is downloaded and ready to install", staged.version);
                return Ok(());
            }
            let exe = su::install(&staged)?;
            println!("installed {} into {}", staged.version, exe.parent().map(|p| p.display().to_string()).unwrap_or_default());
        }
        Cmd::WorkshopItem { id } => {
            let game = open_game(&cli, &store)?;
            let d = stl_core::workshop::details(&game.dir, *id)?;
            println!("{d:#?}");
        }
        Cmd::WorkshopCheck => {
            let game = open_game(&cli, &store)?;
            let (app, user) = stl_core::workshop::check(&game.dir)?;
            println!("Steam API ok: app {app}, account {user}");
        }
        Cmd::News { refresh } => {
            let game = open_game(&cli, &store)?;
            let lang = "en";
            let cards = if *refresh { stl_core::news::refresh(&game.settings.game_id, &game.settings.dist_platform, lang)? } else {
                let c = stl_core::news::load_cached(&game.settings.game_id, &game.settings.dist_platform, lang);
                if c.is_empty() { stl_core::news::load_official_cache(&game.data_dir, lang) } else { c }
            };
            if cards.is_empty() {
                println!("no cached news; try --refresh");
            }
            for c in cards {
                println!("[{}] {}
      {}", c.slot, c.link.as_deref().unwrap_or("(no link)"), c.image.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| c.image_url.unwrap_or_default()));
            }
        }
        Cmd::Plugins => {
            let game = open_game(&cli, &store).ok();
            let (installed, problems) = plugins::list()?;
            if installed.is_empty() {
                println!("no plugins installed (stl plugin install <folder with stl-plugin.json>)");
            }
            for pl in &installed {
                let compat = match game.as_ref().map(|g| pl.compat(g)) {
                    Some(plugins::Compat::Ok) => "build ok",
                    Some(plugins::Compat::Unchecked) | None => "build not declared",
                    Some(plugins::Compat::Mismatch { .. }) => "WRONG BUILD",
                    Some(plugins::Compat::MissingDll(_)) => "DLL MISSING",
                };
                println!("{:<24} {:<8} {:<20} {}{}", pl.manifest.id, pl.manifest.version, compat, pl.manifest.name, if pl.linked { "  (linked)" } else { "" });
            }
            for pr in problems {
                println!("! {pr}");
            }
        }
        Cmd::Plugin { command } => match command {
            PluginCmd::Install { dir, link, version, sha256, yes } => {
                let id = dir.to_string_lossy().to_string();
                if !dir.exists() && stl_core::site::safe_segment(&id, 64) {
                    return site_cmd::install_site_plugin(&id, version.as_deref(), sha256.as_deref(), *yes);
                }
                let p = plugins::install(dir, *link)?;
                println!("{} {} {} ({})", if *link { "linked" } else { "installed" }, p.manifest.id, p.manifest.version, p.dir.display());
            }
            PluginCmd::Remove { id } => {
                plugins::remove(id)?;
                println!("removed {id}");
            }
            PluginCmd::Update { id, check } => {
                let (installed, _) = plugins::list()?;
                let chosen: Vec<_> = installed.iter().filter(|p| id.as_ref().map_or(true, |i| p.manifest.id.eq_ignore_ascii_case(i))).collect();
                if chosen.is_empty() {
                    bail!("no such plugin installed");
                }
                for p in chosen {
                    if p.manifest.update.is_none() {
                        println!("{}: names no repository to update from", p.manifest.id);
                        continue;
                    }
                    match stl_core::updates::check(p) {
                        Ok(None) => println!("{} {}: up to date", p.manifest.id, p.manifest.version),
                        Ok(Some(a)) => {
                            println!("{} {} -> {}  ({})", p.manifest.id, p.manifest.version, a.release.version, a.release.page);
                            if !*check {
                                let n = stl_core::updates::apply(p, &a)?;
                                println!("  installed {} {}", n.manifest.id, n.manifest.version);
                                if !process::find_processes("stellaris.exe").is_empty() {
                                    println!("  the running game keeps the old version until it is started again");
                                }
                            }
                        }
                        Err(e) => println!("{}: {e:#}", p.manifest.id),
                    }
                }
            }
            PluginCmd::Search { query } => {
                use stl_core::pluginindex::{self as idx, Fit, State};
                let game = open_game(&cli, &store).ok();
                let (entries, failed) = idx::fetch_all(&idx::indexes(store.plugin_indexes.as_ref()));
                for (url, why) in &failed {
                    println!("cannot read {url}: {why}");
                }
                let (installed, _) = plugins::list()?;
                let q = query.as_deref().unwrap_or("").to_lowercase();
                let mut shown = 0;
                for e in entries.iter().filter(|e| q.is_empty() || e.id.contains(&q) || e.name.to_lowercase().contains(&q) || e.description.to_lowercase().contains(&q)) {
                    shown += 1;
                    let state = match idx::state(e, &installed) {
                        State::NotInstalled => String::new(),
                        State::Installed => "  [installed]".into(),
                        State::Older(v) => format!("  [installed {v}, update with: stl plugin get {}]", e.id),
                        State::Linked => "  [linked]".into(),
                    };
                    let fit = match game.as_ref().map(|g| e.fits(g)) {
                        Some(Fit::Ok) => "made for this game".to_string(),
                        Some(Fit::Unchecked) | None => "builds not declared".to_string(),
                        Some(Fit::Other(v)) => format!("made for another game version{}", v.map(|v| format!(" ({v})")).unwrap_or_default()),
                    };
                    println!("{} {}  {} by {}{state}", e.id, e.version, e.name, e.author);
                    println!("  {}", e.description);
                    println!("  {fit} · {}", e.page());
                }
                println!("{shown} plugin(s)");
            }
            PluginCmd::Get { id } => {
                use stl_core::pluginindex as idx;
                let (entries, failed) = idx::fetch_all(&idx::indexes(store.plugin_indexes.as_ref()));
                let Some(e) = entries.iter().find(|e| e.id.eq_ignore_ascii_case(id)) else {
                    for (url, why) in &failed {
                        println!("cannot read {url}: {why}");
                    }
                    bail!("no plugin {id:?} in the plugin indexes (stl plugin search)");
                };
                if let Ok(g) = open_game(&cli, &store) {
                    if let idx::Fit::Other(v) = e.fits(&g) {
                        println!("note: {} is made for another game version{}", e.id, v.map(|v| format!(" ({v})")).unwrap_or_default());
                    }
                }
                println!("downloading {} {} from {}", e.id, e.version, e.sources().join(", then "));
                let p = idx::install(e)?;
                println!("installed {} {} into {}", p.manifest.id, p.manifest.version, p.dir.display());
                println!("load it with: stl plugin enable {}", p.manifest.id);
                if !process::find_processes("stellaris.exe").is_empty() {
                    println!("the running game keeps what it has until it is started again");
                }
            }
            PluginCmd::Index { add, remove, reset } => {
                use stl_core::pluginindex as idx;
                let mut list = idx::indexes(store.plugin_indexes.as_ref());
                let mut changed = false;
                if *reset {
                    store.plugin_indexes = None;
                    list = idx::indexes(None);
                    changed = true;
                }
                if let Some(url) = add {
                    if !url.starts_with("https://") {
                        bail!("an index is an https:// address of a plugins.jsonl");
                    }
                    let n = idx::fetch(url)?.len();
                    println!("{url}: {n} plugin(s)");
                    if !list.contains(url) {
                        list.push(url.clone());
                    }
                    changed = true;
                }
                if let Some(url) = remove {
                    list.retain(|u| u != url);
                    changed = true;
                }
                if changed && !*reset {
                    store.plugin_indexes = Some(list.clone());
                }
                if changed {
                    store.save()?;
                }
                for u in &list {
                    println!("{u}");
                }
            }
            PluginCmd::Info { id } => {
                let p = plugins::find(id)?;
                let m = &p.manifest;
                println!("{} {}  {}", m.id, m.version, m.name);
                if !m.description.is_empty() {
                    println!("  {}", m.description);
                }
                println!("  folder   {}{}", p.dir.display(), if p.linked { "  (linked)" } else { "" });
                println!("  dll      {}  sha256 {}", m.dll, p.sha256().unwrap_or_else(|e| format!("({e})")));
                println!("  builds   {}", if m.game.exe_timestamps.is_empty() { "not declared".to_string() } else { m.game.exe_timestamps.join(", ") });
                if m.load.is_premain() {
                    println!("  loaded   before the game starts (on its main thread, before its first instruction)");
                } else {
                    println!("  loaded   {} after {} ms", if m.load.wait == "none" { "when the process starts" } else { "when the game window exists" }, m.load.delay_ms);
                }
                for s in &m.seed_files {
                    println!("  seeds    {} -> game folder/{}", s.from, s.to);
                }
                for c in &m.config {
                    println!("  config   config/{}{}", c.file, c.default.as_ref().map(|d| format!("  (default {d})")).unwrap_or_default());
                }
                if let Some(u) = &m.update {
                    println!("  updates  github.com/{}  {}", u.github, u.asset.as_deref().unwrap_or("*.zip"));
                }
            }
            PluginCmd::Enable { id } | PluginCmd::Disable { id } => {
                let p = plugins::find(id)?;
                let on = matches!(command, PluginCmd::Enable { .. });
                let idx = store.active_index();
                store.playsets[idx].set_plugin(&p.manifest.id, on);
                store.save()?;
                println!("{} {} in the playset {}", if on { "enabled" } else { "disabled" }, p.manifest.id, store.playsets[idx].name);
            }
        },
        Cmd::Recordings => {
            let s = stl_core::recordings::upload_finished(&mut |line| println!("{line}"))?;
            println!("sent {}, already on the site {}, empty {}, older recorder's (kept here) {}, refused {}, failed {}", s.uploaded, s.stored, s.empty, s.kept, s.refused, s.failed);
            if let Some(n) = s.note {
                println!("{n}");
            }
        }
        Cmd::Crash { folder, out } => {
            use stl_core::crashes;
            let folder = match folder {
                Some(f) => f.clone(),
                None => crashes::folders(&open_game(&cli, &store)?.data_dir).pop().context("the game has left no crash folder")?,
            };
            let c = crashes::read(&folder, &stl_core::plugins::list()?.0);
            println!("{}", folder.display());
            println!("{} Stellaris {}: 0x{:08X} {}", c.when, c.game_version, c.code, crashes::code_name(c.code));
            println!("at {}: {:?}", c.place.as_ref().map(|p| p.to_string()).unwrap_or_else(|| "an address in no module".into()), c.verdict);
            for p in c.stack.iter().take(16) {
                println!("  {p}");
            }
            if let Some(out) = out {
                let r = crashes::report(&c, "", stl_core::selfupdate::current_version(), &crashes::Scrubber::for_this_computer())?;
                r.write_to(out)?;
                for (name, b) in &r.files {
                    println!("{} ({} KB)", out.join(name).display(), b.len().div_ceil(1024));
                }
            }
        }
        Cmd::Launch { playset, no_plugins, no_notice, continue_last, alt, dry_run, force, timeout, args } => {
            let game = open_game(&cli, &store)?;
            // last sessions' recordings go while the game starts; the command waits a little for them at the end
            let sending = if *dry_run { None } else { stl_core::recordings::upload_in_background() };
            let opts = launch::Options {
                playset: playset.clone(),
                use_plugins: !*no_plugins,
                continue_last: *continue_last,
                alternative: *alt,
                extra_args: args.clone(),
                dry_run: *dry_run,
                ready_timeout: std::time::Duration::from_secs(*timeout),
                force: *force,
                notice: (!*no_notice).then(|| launch::NoticeWords::for_launch(&store, &game)),
            };
            let report = launch::launch(&game, &store, &opts, &mut |line| println!("{line}"));
            if let Some(h) = sending {
                let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
                while !h.is_finished() && std::time::Instant::now() < until {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
            }
            let report = report?;
            if !report.failed_plugins.is_empty() {
                bail!("{} plugin(s) could not be loaded", report.failed_plugins.len());
            }
        }
        Cmd::Open { link, yes } => {
            let game = open_game(&cli, &store);
            site_cmd::open(&mut store, game.as_ref().map_err(|e| anyhow::anyhow!("{e:#}")), link, *yes)?;
        }
        Cmd::Import { url, data, no_download, yes } => {
            let game = open_game(&cli, &store)?;
            site_cmd::import(&mut store, &game, url.as_deref(), data.as_deref(), *no_download, *yes)?;
        }
        Cmd::Login { code } => site_cmd::login(code.as_deref())?,
        Cmd::Logout => site_cmd::logout()?,
        Cmd::Account => site_cmd::account()?,
        Cmd::WikiEntry { r#mod, workshop, category, no_parse, not_author, yes } => {
            let game = open_game(&cli, &store)?;
            let known = mods::scan(&game.data_dir);
            let m = pick_mod(&known, r#mod)?;
            site_cmd::wiki_entry(m, *workshop, category.as_deref(), !no_parse, *not_author, *yes)?;
        }
        Cmd::Stop => {
            let pids = process::find_processes("stellaris.exe");
            if pids.is_empty() {
                println!("Stellaris is not running");
            }
            for pid in pids {
                process::terminate(pid)?;
                println!("closed pid {pid}");
            }
        }
        Cmd::Inject { dll, pid } => {
            let pid = match pid {
                Some(p) => *p,
                None => *process::find_processes("stellaris.exe").first().context("Stellaris is not running")?,
            };
            process::inject(pid, dll)?;
            println!("loaded {} into pid {pid}", dll.display());
        }
    }
    Ok(())
}
