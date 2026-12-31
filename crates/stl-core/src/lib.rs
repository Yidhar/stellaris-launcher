//! The core of the Stellaris launcher: finds the game, reads its mods and the official launcher's playsets, keeps our own playsets and DLL
//! plugins, writes what the game reads and starts it. The command line (`stl`) and the window are thin layers over this crate.

pub mod artwork;
pub mod bucket;
pub mod configsync;
pub mod crashes;
pub mod dlc;
pub mod dlcload;
pub mod game;
pub mod gamesettings;
pub mod import;
pub mod install;
pub mod ironman;
pub mod conflicts;
pub mod leveldb;
pub mod selfupdate;
pub mod signed;
pub mod site;
pub mod relay;
pub mod launch;
pub mod modmake;
pub mod minidump;
pub mod mods;
pub mod net;
pub mod news;
pub mod official;
pub mod paths;
pub mod pe;
pub mod pluginindex;
pub mod plugins;
pub mod process;
pub mod recordings;
pub mod saves;
pub mod script;
pub mod store;
pub mod textenc;
pub mod updates;
pub mod uploadcheck;
pub mod workshop;

pub use anyhow::{anyhow, bail, Context, Result};
