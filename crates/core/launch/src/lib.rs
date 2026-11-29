//! What happens around the window: the crash report and the log file, the command line, the
//! URLs the OS hands the app, and the `notvscode` command in `PATH`. No gpui: every function
//! takes the directories it touches, so nothing here reads the user's HOME by itself.
pub mod cli;
pub mod crash;
pub mod install;
pub mod logfile;
pub mod urls;
